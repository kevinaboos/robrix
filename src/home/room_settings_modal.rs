//! A modal dialog for changing a room's settings, e.g., its name, topic, avatar, and who can join it.
//!
//! It only shows the settings that the user is allowed to change.

use std::{borrow::Cow, future::Future};

use makepad_widgets::*;
use matrix_sdk::{
    Room,
    room::RoomMemberRole,
    ruma::{
        Int, OwnedRoomAliasId, OwnedRoomId, UInt,
        api::client::room::Visibility,
        events::{
            MessageLikeEventType, StateEventType, TimelineEventType,
            room::{
                avatar::ImageInfo,
                guest_access::{GuestAccess, RoomGuestAccessEventContent},
                history_visibility::HistoryVisibility,
                join_rules::{AllowRule, JoinRule, Restricted},
                power_levels::{RoomPowerLevels, RoomPowerLevelsEventContent},
            },
        },
    },
};

use crate::{
    home::create_room_modal::{HISTORY_VISIBILITY_OPTIONS, JOIN_RULE_OPTIONS, parse_new_address},
    room::{RoomAvatar, room_info::{get_rooms_list_avatar, space_members, who_can_post}, room_topic::topic_content_from_markdown},
    room_info_sync::{are_guests_allowed, get_join_rule, look_up_stored_details},
    shared::{
        avatar::{AvatarKind, AvatarWidgetExt},
        file_upload_modal::{AvatarImagePicked, FileUploadMetadata, pick_avatar_image},
        icon_button::set_icon_button_enabled,
        popup_list::{PopupKind, enqueue_popup_notification},
    },
    sliding_sync::{MatrixRequest, UserPowerLevels, current_user_id, is_offline, submit_async_request, upload_avatar_image, wait_to_retry_if_offline},
    utils::{NO_CONNECTION_TEXT, RoomNameId, explain_matrix_error},
};

/// The buttons only stay in place if they leave at least this much space for the scrolling settings above them,
/// which is enough for a long topic (that scrolls by itself) and some space around it to scroll the settings.
const MIN_SETTINGS_HEIGHT: f64 = 200.0;

/// The power level that it takes to send messages if only moderators can.
const MODERATOR_POWER_LEVEL: i32 = 50;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // One of the settings, which is hidden if the user can't change it.
    let RoomSetting = View {
        width: Fill, height: Fit
        flow: Down
    }

    // A toggle that's disabled until we've asked the server whether it's on, which is usually too quick
    // for its label to change color too.
    let FetchedToggle = FormToggle {
        draw_text +: { color_disabled: (theme.color_label_outer) }
    }

    mod.widgets.RoomSettingsModal = set_type_default() do #(RoomSettingsModal::register_widget(vm)) {
        ..mod.widgets.LargeModal

        cancel_icon_color: (COLOR_TEXT)
        save_icon_color: (COLOR_FG_ACCEPT_GREEN)
        icon_color_disabled: (COLOR_FG_DISABLED)

        width: Fill {max: 700}
        // The space above the settings scrolls with them, and the space at the bottom belongs to the buttons.
        padding: Inset{left: 25, right: 25}

        // `draw_walk()` limits this height, such that only the settings scroll and the buttons below them stay visible.
        scroll_view := View {
            width: Fill, height: Fit
            flow: Down
            // Most of the space above the buttons is part of this view, so if it has to scroll,
            // it runs down to just above them.
            margin: Inset{bottom: -28}
            padding: Inset{top: 20, bottom: 28}
            // The modal has empty space around the settings, so the bar goes there instead of on top of them.
            scroll_bars: ScrollBars {
                show_scroll_x: false, show_scroll_y: true
                bars_outside_view: true
                scroll_bar_y: ScrollBar {drag_scrolling: true}
            }

            title := ModalTitle {}

            form := View {
                width: Fill, height: Fit
                flow: Down
                // Labels have space above them, which the first visible setting doesn't need.
                margin: Inset{top: -36}

                avatar_setting := RoomSetting {
                    padding: Inset{top: 36}
                    avatar_chooser := mod.widgets.AvatarChooser {}
                }

                name_setting := RoomSetting {
                    FieldLabel { text: "Name" }
                    name_input := FormTextInput {}
                }

                topic_setting := RoomSetting {
                    FieldLabel { text: "Topic" }
                    topic_input := FormTextInput {
                        // A long topic scrolls by itself, so this leaves enough space around it to scroll the form.
                        height: Fit { max: FitBound.Rel{base: Base.Full, factor: 0.3} }
                        is_multiline: true
                        empty_text: "What is this room about?"
                    }
                }

                addresses_setting := RoomSetting {
                    FieldLabel { text: "Addresses" }
                    address_list_box := mod.widgets.SettingsListBox {
                        margin: Inset{bottom: 5}
                        address_list := FlatList {
                            width: Fill, height: Fit
                            flow: Down
                            scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false }

                            address_entry := View {
                                width: Fill, height: Fit
                                flow: Down
                                View {
                                    width: Fill, height: Fit
                                    flow: Right, spacing: 8
                                    // Leaves at least 60 for the address beside the button.
                                    stack_below_width: 160
                                    align: Align{y: 0.5}
                                    padding: Inset{left: 12, right: 10, top: 5, bottom: 5}
                                    max_side_padding: "8%"
                                    View {
                                        width: Fill, height: Fit
                                        // An address that's too long breaks instead of getting smaller than the others.
                                        main_address_button := mod.widgets.RobrixSettingsRadioButton {
                                            draw_text +: { shrink_to_fit: false }
                                        }
                                    }
                                    remove_address_button := RobrixNegativeIconButton {
                                        spacing: 0
                                        padding: 10
                                        draw_icon.svg: (ICON_TRASH)
                                        icon_walk: Walk{width: 16, height: 16}
                                    }
                                }

                                // Hidden beneath the last entry, which sits on the list's border.
                                separator := LineH { padding: 10, margin: Inset{left: 5, right: 5} }
                            }
                        }
                    }
                    add_address_row := mod.widgets.SettingsAddRow {
                        margin: 0
                        input +: { empty_text: "Add an address, like my-room" }
                    }
                    FieldDescription { text: "People can use these to find, join, and link to the room. The selected one is its main address." }
                }

                join_rule_setting := RoomSetting {
                    FieldLabel { text: "Who can join" }
                    join_rule_dropdown := FormDropDown {}
                    join_rule_description := FieldDescription {}
                }

                room_directory_setting := RoomSetting {
                    room_directory_toggle := FetchedToggle {}
                    room_directory_description := FieldDescription {}
                }

                guest_access_setting := RoomSetting {
                    guest_access_toggle := FetchedToggle { text: "Allow guests to join" }
                    guest_access_description := FieldDescription {}
                }

                history_setting := RoomSetting {
                    FieldLabel { text: "Who can read its history" }
                    history_dropdown := FormDropDown {}
                    history_description := FieldDescription {}
                }

                posting_setting := RoomSetting {
                    limited_posting_toggle := FormToggle {}
                    FieldDescription { text: "Everyone else can only read its messages." }
                }

                encryption_setting := RoomSetting {
                    encryption_toggle := FormToggle { text: "End-to-end encryption" }
                    FieldDescription { text: "Only its members can read its new messages. This can't be turned off later." }
                }
            }

            // Takes the form's place while the user confirms that they want to turn on encryption.
            encryption_warning := ModalBody {
                visible: false
                text: "This can't be turned off later. Bots and bridges in this room may stop working."
            }
        }

        buttons_view := ModalButtonsRow {
            padding: Inset{bottom: 25}
            // The settings above use most of this space, so it never shrinks.
            space_above +: { height: 40 }

            cancel_button := RobrixNeutralIconButton {
                width: (MODAL_BUTTON_WIDTH)
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Cancel"
            }

            back_button := RobrixNeutralIconButton {
                visible: false
                width: (MODAL_BUTTON_WIDTH)
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_ARROW_LEFT)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Go Back"
            }

            save_button := RobrixPositiveIconButton {
                width: (MODAL_BUTTON_WIDTH)
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Save"
            }
        }
    }
}

/// Actions that open or close the [`RoomSettingsModal`].
#[derive(Clone, Debug)]
pub enum RoomSettingsModalAction {
    Open(Box<RoomSettingsDetails>),
    Close,
}

/// Actions posted to the [`RoomSettingsModal`] from background tasks.
#[derive(Debug)]
pub enum RoomSettingsAction {
    /// We got the settings that only the room's server knows, or couldn't get them for the given reason.
    Fetched {
        room_id: OwnedRoomId,
        is_in_room_directory: Result<bool, Cow<'static, str>>,
        are_guests_allowed: Result<bool, Cow<'static, str>>,
    },
    /// We're done saving the user's changes, and already told them about those that failed.
    Saved {
        room_id: OwnedRoomId,
        failed_changes: Box<RoomSettingsChanges>,
    },
}

/// A room's settings that the user can change, except for its avatar.
#[derive(Clone, Debug, PartialEq)]
pub struct EditableRoomSettings {
    name: String,
    /// The topic as it was written, in Markdown.
    topic: String,
    main_address: Option<OwnedRoomAliasId>,
    /// All of the room's addresses, including the main one.
    addresses: Vec<OwnedRoomAliasId>,
    join_rule: JoinRule,
    /// Whether the room is listed in our homeserver's room directory, if we know that yet.
    is_in_room_directory: Option<bool>,
    /// Whether guests can join, if we know that yet.
    are_guests_allowed: Option<bool>,
    history_visibility: HistoryVisibility,
    /// Whether only some of the room's members can send messages.
    is_posting_limited: bool,
    is_encrypted: bool,
}

/// A change to a room's avatar.
#[derive(Clone, Debug)]
enum AvatarChange {
    Replace(Box<FileUploadMetadata>),
    Remove,
}

/// The changes that the user made to a room's settings.
#[derive(Clone, Debug)]
pub struct RoomSettingsChanges {
    old: EditableRoomSettings,
    new: EditableRoomSettings,
    avatar: Option<AvatarChange>,
}
impl RoomSettingsChanges {
    fn is_empty(&self) -> bool {
        self.old == self.new && self.avatar.is_none()
    }
}

/// A room's current settings, and which of them the user can change.
#[derive(Clone, Debug)]
pub struct RoomSettingsDetails {
    room_name_id: RoomNameId,
    settings: EditableRoomSettings,
    user_power_levels: UserPowerLevels,
    /// The rules for who can join that the user can choose from, each with its label and description.
    join_rule_options: Vec<(JoinRule, String, String)>,
    /// The lowest role that can send messages, or the one that could if the user limited that.
    posting_role: RoomMemberRole,
    can_change_posting: bool,
}

#[derive(Script, Widget)]
pub struct RoomSettingsModal {
    #[deref] view: View,
    #[live] cancel_icon_color: Vec4f,
    #[live] save_icon_color: Vec4f,
    #[live] icon_color_disabled: Vec4f,

    /// The room's settings when we opened, plus what we've saved since.
    #[rust] details: Option<Box<RoomSettingsDetails>>,
    #[rust] avatar_change: Option<AvatarChange>,
    /// The addresses and main address that the user has chosen so far.
    #[rust] addresses: Vec<OwnedRoomAliasId>,
    #[rust] main_address: Option<OwnedRoomAliasId>,
    /// Whether the user is confirming that they want to turn on encryption.
    #[rust] is_confirming: bool,
    #[rust] is_saving: bool,
    /// The height of the buttons in the last draw, which starts out as that of one row.
    #[rust(117.0)] buttons_height: f64,
}

impl ScriptHook for RoomSettingsModal {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A theme switch or a rotation resets the icons of disabled buttons, so we set them again.
        vm.with_cx_mut(|cx| self.show_buttons(cx));
    }
}

impl Widget for RoomSettingsModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // The user can't change the form while we're saving it.
        if self.is_saving && matches!(event, Event::MouseDown(_) | Event::TouchUpdate(_) | Event::KeyDown(_)) {
            return;
        }
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // If there's too little space for the settings above the buttons, the whole modal scrolls instead.
        let max_settings_height = cx.turtle().inner_height() - walk.margin.height() - self.buttons_height;
        if let Some(mut scroll_view) = self.view.view(cx, ids!(scroll_view)).borrow_mut() {
            scroll_view.walk.height = Size::Fit {
                min: None,
                max: (max_settings_height >= MIN_SETTINGS_HEIGHT).then_some(FitBound::Abs(max_settings_height)),
            };
        }

        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            let list_ref = step.as_flat_list();
            let Some(mut list) = list_ref.borrow_mut() else { continue };
            for (index, address) in self.addresses.iter().enumerate() {
                let key = LiveId::from_str(address.as_str());
                let is_new_row = !list.items.contains_key(&key);
                let Some(row) = list.item(cx, key, id!(address_entry)) else { continue };
                let main_address_button = row.radio_button(cx, ids!(main_address_button));
                let is_main = self.main_address.as_ref() == Some(address);
                if is_new_row {
                    main_address_button.set_text(address.as_str());
                }
                if is_new_row || main_address_button.active(cx) != is_main {
                    main_address_button.set_active(cx, is_main, Animate::No);
                }
                row.view(cx, ids!(separator)).set_visible(cx, index + 1 < self.addresses.len());
                row.draw_all(cx, scope);
            }
            // Drop the rows of any addresses that were removed.
            list.items.retain_visible();
        }

        // If the height is a new one, e.g., since the buttons now take up two rows, draw again to go by it.
        let buttons_height = self.view.view(cx, ids!(buttons_view)).area().rect(cx).size.y;
        if self.buttons_height != buttons_height {
            self.buttons_height = buttons_height;
            cx.redraw_area_in_draw(self.view.area());
        }
        DrawStep::done()
    }
}

impl WidgetMatchEvent for RoomSettingsModal {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        if actions.iter().any(|action| matches!(action.downcast_ref(), Some(ModalAction::Dismissed))) {
            self.details = None;
            self.avatar_change = None;
            // The hidden image would otherwise keep the whole picked picture in memory.
            self.view.avatar(cx, ids!(avatar)).image(cx, ids!(img_view.img)).set_texture(cx, None);
            return;
        }

        for action in actions {
            match action.downcast_ref() {
                Some(RoomSettingsAction::Fetched { room_id, is_in_room_directory, are_guests_allowed }) if self.is_showing_room(room_id) => {
                    self.show_fetched_settings(cx, is_in_room_directory, are_guests_allowed);
                }
                Some(RoomSettingsAction::Saved { room_id, failed_changes }) if self.is_saving && self.is_showing_room(room_id) => {
                    if failed_changes.is_empty() {
                        cx.action(RoomSettingsModalAction::Close);
                        return;
                    }
                    if let Some(details) = self.details.as_mut() {
                        let settings = std::mem::replace(&mut details.settings, failed_changes.old.clone());
                        // We may have fetched these while we were saving.
                        details.settings.is_in_room_directory = details.settings.is_in_room_directory.or(settings.is_in_room_directory);
                        details.settings.are_guests_allowed = details.settings.are_guests_allowed.or(settings.are_guests_allowed);
                    }
                    self.avatar_change = failed_changes.avatar.clone();
                    self.is_saving = false;
                    self.is_confirming = false;
                    self.show_state(cx);
                }
                _ => {}
            }
            if let Some(picked_image) = action.downcast_ref::<AvatarImagePicked>() {
                self.avatar_change = Some(AvatarChange::Replace(Box::new(picked_image.file_data.clone())));
                let texture = picked_image.take_texture(cx);
                self.show_changed_avatar(cx, texture);
            }
        }
        let Some(details) = self.details.as_ref() else { return };

        if self.view.button(cx, ids!(cancel_button)).clicked(actions) {
            cx.action(RoomSettingsModalAction::Close);
            return;
        }
        if self.view.button(cx, ids!(back_button)).clicked(actions) {
            self.is_confirming = false;
            self.show_state(cx);
            return;
        }

        if let Some(index) = self.view.drop_down2(cx, ids!(join_rule_dropdown)).changed(actions)
            && let Some((_, _, description)) = details.join_rule_options.get(index)
        {
            self.view.label(cx, ids!(join_rule_description)).set_text(cx, description);
        }
        if let Some(index) = self.view.drop_down2(cx, ids!(history_dropdown)).changed(actions)
            && let Some((_, _, description)) = HISTORY_VISIBILITY_OPTIONS.get(index)
        {
            self.view.label(cx, ids!(history_description)).set_text(cx, description);
        }

        if self.view.button(cx, ids!(choose_avatar_button)).clicked(actions) {
            pick_avatar_image();
        }
        if self.view.button(cx, ids!(remove_avatar_button)).clicked(actions) {
            self.avatar_change = Some(AvatarChange::Remove);
            self.show_changed_avatar(cx, None);
        }

        for (key, row) in self.view.flat_list(cx, ids!(address_list)).items_with_actions(actions) {
            let Some(index) = self.addresses.iter().position(|address| LiveId::from_str(address.as_str()) == key) else { continue };
            if row.radio_button(cx, ids!(main_address_button)).clicked(actions) {
                self.main_address = Some(self.addresses[index].clone());
                self.redraw(cx);
            }
            if row.button(cx, ids!(remove_address_button)).clicked(actions) {
                let removed_address = self.addresses.remove(index);
                if self.main_address == Some(removed_address) {
                    self.main_address = self.addresses.first().cloned();
                }
                self.show_addresses(cx);
            }
        }
        if self.view.button(cx, ids!(add_address_row.add_button)).clicked(actions)
            || self.view.text_input(cx, ids!(add_address_row.input)).returned(actions).is_some()
        {
            self.add_entered_address(cx);
        }

        if self.view.button(cx, ids!(save_button)).clicked(actions) {
            self.save(cx);
        }
    }
}

impl RoomSettingsModal {
    fn is_showing_room(&self, room_id: &OwnedRoomId) -> bool {
        self.details.as_ref().is_some_and(|details| details.room_name_id.room_id() == room_id)
    }

    /// Shows the given settings of a room, which replace those that we showed before.
    fn show(&mut self, cx: &mut Cx, details: Box<RoomSettingsDetails>) {
        let RoomSettingsDetails { room_name_id, settings, user_power_levels, join_rule_options, posting_role, can_change_posting } = &*details;
        for (setting, can_change) in [
            (ids!(avatar_setting), user_power_levels.contains(UserPowerLevels::RoomAvatar)),
            (ids!(name_setting), user_power_levels.contains(UserPowerLevels::RoomName)),
            (ids!(topic_setting), user_power_levels.contains(UserPowerLevels::RoomTopic)),
            (ids!(addresses_setting), user_power_levels.contains(UserPowerLevels::RoomCanonicalAlias)),
            (ids!(join_rule_setting), user_power_levels.contains(UserPowerLevels::RoomJoinRules)),
            // Servers only let those who can change its addresses list a room in their room directory.
            (ids!(room_directory_setting), user_power_levels.contains(UserPowerLevels::RoomCanonicalAlias)),
            (ids!(guest_access_setting), user_power_levels.contains(UserPowerLevels::RoomGuestAccess)),
            (ids!(history_setting), user_power_levels.contains(UserPowerLevels::RoomHistoryVisibility)),
            (ids!(posting_setting), *can_change_posting),
            (ids!(encryption_setting), user_power_levels.contains(UserPowerLevels::RoomEncryption) && !settings.is_encrypted),
        ] {
            self.view.view(cx, setting).set_visible(cx, can_change);
        }

        let room_avatar = get_rooms_list_avatar(cx, room_name_id);
        self.view.avatar(cx, ids!(avatar)).show_room(cx, &room_avatar, None);
        // A room without an avatar may show the avatar of the one other person in it, which can't be removed.
        let has_avatar = room_avatar.image.is_some_and(|image| image.kind == AvatarKind::Room);
        self.view.button(cx, ids!(remove_avatar_button)).set_visible(cx, has_avatar);

        let name_input = self.view.text_input(cx, ids!(name_input));
        name_input.set_text(cx, &settings.name);
        // A room without a name is usually called after the people in it.
        name_input.set_empty_text(cx, match settings.name.is_empty() && !room_name_id.is_empty() {
            true => room_name_id.display().into_owned(),
            false => String::from("Enter a name for the room..."),
        });
        self.view.text_input(cx, ids!(topic_input)).set_text(cx, &settings.topic);
        self.view.text_input(cx, ids!(add_address_row.input)).set_text(cx, "");

        let join_rule_index = join_rule_options.iter().position(|(join_rule, ..)| *join_rule == settings.join_rule).unwrap_or(0);
        let join_rule_dropdown = self.view.drop_down2(cx, ids!(join_rule_dropdown));
        join_rule_dropdown.set_labels(cx, join_rule_options.iter().map(|(_, label, _)| label.clone()).collect());
        join_rule_dropdown.set_selected_item(cx, join_rule_index);
        let join_rule_description = join_rule_options.get(join_rule_index).map_or("", |(_, _, description)| description);
        self.view.label(cx, ids!(join_rule_description)).set_text(cx, join_rule_description);

        let history_index = HISTORY_VISIBILITY_OPTIONS.iter()
            .position(|(history_visibility, ..)| *history_visibility == settings.history_visibility)
            .unwrap_or(0);
        let history_dropdown = self.view.drop_down2(cx, ids!(history_dropdown));
        history_dropdown.set_labels(cx, HISTORY_VISIBILITY_OPTIONS.iter().map(|(_, label, _)| label.to_string()).collect());
        history_dropdown.set_selected_item(cx, history_index);
        self.view.label(cx, ids!(history_description)).set_text(cx, HISTORY_VISIBILITY_OPTIONS[history_index].2);

        let limited_posting_toggle = self.view.check_box(cx, ids!(limited_posting_toggle));
        limited_posting_toggle.set_text(&format!("{} can post", who_can_post(posting_role)));
        limited_posting_toggle.set_active(cx, settings.is_posting_limited, Animate::No);
        self.view.check_box(cx, ids!(encryption_toggle)).set_active(cx, settings.is_encrypted, Animate::No);

        // These can't be changed until we know what they are.
        let own_server = current_user_id().map(|user_id| user_id.server_name().to_string()).unwrap_or_default();
        let room_directory_toggle = self.view.check_box(cx, ids!(room_directory_toggle));
        room_directory_toggle.set_text(&format!("List in {own_server}'s room directory"));
        for (toggle, description, text) in [
            (room_directory_toggle, ids!(room_directory_description), "People can find it by searching the room directory."),
            (self.view.check_box(cx, ids!(guest_access_toggle)), ids!(guest_access_description), "Guests can join without a full account."),
        ] {
            toggle.set_active(cx, false, Animate::No);
            toggle.set_disabled(cx, true);
            self.view.label(cx, description).set_text(cx, text);
        }

        self.addresses = settings.addresses.clone();
        self.main_address = settings.main_address.clone();
        self.avatar_change = None;
        self.is_confirming = false;
        self.is_saving = false;
        self.details = Some(details);
        self.show_addresses(cx);
        self.show_state(cx);
        self.view.view(cx, ids!(scroll_view)).set_scroll_pos(cx, Vec2d::default());
    }

    /// Shows the form or the warning about encryption, and the buttons for our current state.
    fn show_state(&mut self, cx: &mut Cx) {
        // Hidden text inputs still get key presses, and so do those in a form that's being saved.
        if self.is_confirming || self.is_saving {
            cx.set_key_focus(Area::Empty);
        }
        self.view.label(cx, ids!(title)).set_text(cx, if self.is_confirming { "Turn On End-to-End Encryption?" } else { "Room Settings" });
        self.view.view(cx, ids!(form)).set_visible(cx, !self.is_confirming);
        self.view.label(cx, ids!(encryption_warning)).set_visible(cx, self.is_confirming);
        self.show_buttons(cx);
        self.redraw(cx);
    }

    fn show_buttons(&mut self, cx: &mut Cx) {
        self.view.button(cx, ids!(save_button)).set_text(cx, if self.is_saving { "Saving…" } else { "Save" });
        for (button, is_shown, icon_color) in [
            (ids!(cancel_button), !self.is_confirming, self.cancel_icon_color),
            (ids!(back_button), self.is_confirming, self.cancel_icon_color),
            (ids!(save_button), true, self.save_icon_color),
        ] {
            let button = self.view.button(cx, button);
            button.set_visible(cx, is_shown);
            set_icon_button_enabled(cx, &button, !self.is_saving, icon_color, self.icon_color_disabled);
            button.reset_hover(cx);
        }
    }

    fn show_addresses(&mut self, cx: &mut Cx) {
        self.view.view(cx, ids!(address_list_box)).set_visible(cx, !self.addresses.is_empty());
        self.redraw(cx);
    }

    /// Shows the avatar that the user just picked, or the first letter of the room's name if they removed it.
    fn show_changed_avatar(&mut self, cx: &mut Cx, picked_image: Option<Texture>) {
        let Some(details) = self.details.as_ref() else { return };
        let avatar = self.view.avatar(cx, ids!(avatar));
        match picked_image {
            Some(texture) => avatar.show_picked_image(cx, texture),
            None => {
                avatar.show_room(cx, &RoomAvatar::new(&details.room_name_id, None, &[]), None);
                // The hidden image would otherwise keep the whole picked picture in memory.
                avatar.image(cx, ids!(img_view.img)).set_texture(cx, None);
            }
        }
        let is_removed = matches!(self.avatar_change, Some(AvatarChange::Remove));
        self.view.button(cx, ids!(remove_avatar_button)).set_visible(cx, !is_removed);
        self.redraw(cx);
    }

    /// Shows the settings that we had to ask our homeserver for, and lets the user change them.
    fn show_fetched_settings(
        &mut self,
        cx: &mut Cx,
        is_in_room_directory: &Result<bool, Cow<'static, str>>,
        are_guests_allowed: &Result<bool, Cow<'static, str>>,
    ) {
        for (toggle, description, result) in [
            (ids!(room_directory_toggle), ids!(room_directory_description), is_in_room_directory),
            (ids!(guest_access_toggle), ids!(guest_access_description), are_guests_allowed),
        ] {
            match result {
                Ok(is_on) => {
                    let toggle = self.view.check_box(cx, toggle);
                    toggle.set_disabled(cx, false);
                    toggle.set_active(cx, *is_on, Animate::Yes);
                }
                Err(error) => self.view.label(cx, description).set_text(cx, &format!("Couldn't get this setting: {error}")),
            }
        }
        if let Some(details) = self.details.as_mut() {
            details.settings.is_in_room_directory = is_in_room_directory.as_ref().ok().copied();
            details.settings.are_guests_allowed = are_guests_allowed.as_ref().ok().copied();
        }
        self.redraw(cx);
    }

    /// Adds the address that the user entered, if there is one. If it isn't valid, this tells them so and returns `false`.
    fn add_entered_address(&mut self, cx: &mut Cx) -> bool {
        let Some(own_server) = current_user_id().map(|user_id| user_id.server_name().to_owned()) else { return false };
        let address_input = self.view.text_input(cx, ids!(add_address_row.input));
        match parse_new_address(&address_input.text(), &own_server) {
            Ok(Some(address)) => {
                if self.addresses.is_empty() {
                    self.main_address = Some(address.clone());
                }
                if !self.addresses.contains(&address) {
                    self.addresses.push(address);
                }
                address_input.set_text(cx, "");
                self.show_addresses(cx);
                true
            }
            Ok(None) => true,
            Err(error) => {
                enqueue_popup_notification(error, PopupKind::Error, Some(5.0));
                address_input.set_key_focus(cx);
                false
            }
        }
    }

    /// Saves the user's changes, or first asks them to confirm that they want to turn on encryption.
    fn save(&mut self, cx: &mut Cx) {
        if !self.add_entered_address(cx) { return }
        let Some(details) = self.details.as_ref() else { return };
        let old = details.settings.clone();
        let new = EditableRoomSettings {
            name: self.view.text_input(cx, ids!(name_input)).text().trim().to_owned(),
            topic: self.view.text_input(cx, ids!(topic_input)).text().trim().to_owned(),
            main_address: self.main_address.clone(),
            addresses: self.addresses.clone(),
            join_rule: details.join_rule_options.get(self.view.drop_down2(cx, ids!(join_rule_dropdown)).selected_item())
                .map_or_else(|| old.join_rule.clone(), |(join_rule, ..)| join_rule.clone()),
            is_in_room_directory: old.is_in_room_directory.map(|_| self.view.check_box(cx, ids!(room_directory_toggle)).active(cx)),
            are_guests_allowed: old.are_guests_allowed.map(|_| self.view.check_box(cx, ids!(guest_access_toggle)).active(cx)),
            history_visibility: HISTORY_VISIBILITY_OPTIONS.get(self.view.drop_down2(cx, ids!(history_dropdown)).selected_item())
                .map_or_else(|| old.history_visibility.clone(), |(history_visibility, ..)| history_visibility.clone()),
            is_posting_limited: self.view.check_box(cx, ids!(limited_posting_toggle)).active(cx),
            is_encrypted: self.view.check_box(cx, ids!(encryption_toggle)).active(cx),
        };
        let changes = RoomSettingsChanges { old, new, avatar: self.avatar_change.clone() };
        if changes.is_empty() {
            cx.action(RoomSettingsModalAction::Close);
            return;
        }
        if changes.new.is_encrypted && !changes.old.is_encrypted && !self.is_confirming {
            self.is_confirming = true;
            self.show_state(cx);
            return;
        }
        submit_async_request(MatrixRequest::SaveRoomSettings {
            room_id: details.room_name_id.room_id().clone(),
            changes: Box::new(changes),
        });
        self.is_saving = true;
        self.show_state(cx);
    }
}

impl RoomSettingsModalRef {
    /// See [`RoomSettingsModal::show()`].
    pub fn show(&self, cx: &mut Cx, details: Box<RoomSettingsDetails>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx, details);
    }
}

/// Opens the [`RoomSettingsModal`] with the given room's settings,
/// and then fetches those that only its server knows, which are posted as [`RoomSettingsAction::Fetched`].
pub async fn open_room_settings(room: Room) {
    let power_levels = room.power_levels_or_default().await;
    let stored = look_up_stored_details(&room).await;
    let (join_rule, joinable_from) = get_join_rule(&room);
    let encryption_state = room.encryption_state();
    let mut addresses = room.alt_aliases();
    if let Some(main_address) = room.canonical_alias()
        && !addresses.contains(&main_address)
    {
        addresses.insert(0, main_address);
    }
    let settings = EditableRoomSettings {
        name: room.name().unwrap_or_default().trim().to_owned(),
        topic: room.topic().unwrap_or_default().trim().to_owned(),
        main_address: room.canonical_alias(),
        addresses,
        join_rule,
        is_in_room_directory: None,
        are_guests_allowed: None,
        history_visibility: room.history_visibility_or_default(),
        is_posting_limited: stored.posting_role.is_some(),
        // If we don't know, we don't offer to turn it on.
        is_encrypted: encryption_state.is_encrypted() || encryption_state.is_unknown(),
    };
    let room_id = room.room_id().to_owned();
    Cx::post_action(RoomSettingsModalAction::Open(Box::new(RoomSettingsDetails {
        room_name_id: RoomNameId::from_cached_name(&room),
        join_rule_options: get_join_rule_options(&room, &settings.join_rule, joinable_from, stored.spaces.into_iter().map(|(space, _)| space).collect()),
        settings,
        user_power_levels: UserPowerLevels::from(&power_levels, room.own_user_id()),
        posting_role: stored.posting_role.unwrap_or(RoomMemberRole::Moderator),
        can_change_posting: can_change_posting(&room, &power_levels),
    })));

    let (is_in_room_directory, are_guests_allowed) = tokio::join!(
        retry_while_offline(|| async {
            Ok(room.privacy_settings().get_room_visibility().await? == Visibility::Public)
        }),
        retry_while_offline(|| are_guests_allowed(&room)),
    );
    let explain = |setting: &str, result: matrix_sdk::Result<bool>| result.map_err(|e| {
        error!("Failed to get {setting} of room {}: {e:?}", room.room_id());
        explain_matrix_error(&e)
    });
    Cx::post_action(RoomSettingsAction::Fetched {
        room_id,
        is_in_room_directory: explain("the directory visibility", is_in_room_directory),
        are_guests_allowed: explain("the guest access", are_guests_allowed),
    });
}

/// Returns the rules for who can join that the user can choose from, each with its label and description.
fn get_join_rule_options(
    room: &Room,
    current_rule: &JoinRule,
    joinable_from: Vec<Option<RoomNameId>>,
    spaces: Vec<RoomNameId>,
) -> Vec<(JoinRule, String, String)> {
    let supported_rules = room.clone_info().room_version_rules_or_default().authorization;
    let mut options: Vec<_> = JOIN_RULE_OPTIONS.iter()
        .filter(|(join_rule, ..)| *join_rule != JoinRule::Knock || supported_rules.knocking)
        .map(|(join_rule, label, description)| (join_rule.clone(), label.to_string(), description.to_string()))
        .collect();
    // The user can also let the members of the room's spaces join, or keep a rule that already lets the members of some spaces join.
    let space_rule = if !joinable_from.is_empty() {
        Some((current_rule.clone(), joinable_from))
    } else if supported_rules.restricted_join_rule && !spaces.is_empty() {
        let allowed_rooms = spaces.iter().map(|space| AllowRule::room_membership(space.room_id().clone())).collect();
        Some((JoinRule::Restricted(Restricted::new(allowed_rooms)), spaces.into_iter().map(Some).collect()))
    } else {
        None
    };
    if let Some((join_rule, joinable_from)) = space_rule {
        let (or_ask, description) = match join_rule {
            JoinRule::KnockRestricted(_) => (", or ask to join", "They can join without being invited. Everyone else can ask to join."),
            _ => ("", "They can join without being invited. Everyone else needs an invite."),
        };
        // "Anyone" stays last.
        options.insert(options.len() - 1, (join_rule, format!("{}{or_ask}", space_members(&joinable_from)), description.to_owned()));
    }
    if !options.iter().any(|(join_rule, ..)| join_rule == current_rule) {
        options.push((current_rule.clone(), current_rule.as_str().to_owned(), String::new()));
    }
    options
}

/// Returns whether the user can change who can send messages in the given room.
fn can_change_posting(room: &Room, power_levels: &RoomPowerLevels) -> bool {
    let own_level = power_levels.for_user(room.own_user_id());
    // Nobody can change a power level that's higher than their own, or set one to more than that.
    own_level >= power_levels.for_state(StateEventType::RoomPowerLevels)
        && own_level >= power_levels.for_message(MessageLikeEventType::RoomMessage)
        && own_level >= power_levels.for_message(MessageLikeEventType::RoomEncrypted)
        && own_level >= power_levels.events_default
        && own_level >= Int::from(MODERATOR_POWER_LEVEL)
}

/// Lets either just moderators or all members send messages in the given room.
async fn set_is_posting_limited(room: &Room, is_posting_limited: bool) -> matrix_sdk::Result<()> {
    let mut power_levels = room.power_levels().await?;
    let required_level = if is_posting_limited { MODERATOR_POWER_LEVEL.into() } else { power_levels.users_default };
    power_levels.events_default = required_level;
    // If the room has power levels for just its messages, those override the default.
    for message_type in [TimelineEventType::RoomMessage, TimelineEventType::RoomEncrypted] {
        if let Some(message_level) = power_levels.events.get_mut(&message_type) {
            *message_level = required_level;
        }
    }
    room.send_state_event(RoomPowerLevelsEventContent::try_from(power_levels)?).await?;
    Ok(())
}

/// Sends the given request, again and again for as long as we're offline.
async fn retry_while_offline<T, F: Future<Output = matrix_sdk::Result<T>>>(send_request: impl Fn() -> F) -> matrix_sdk::Result<T> {
    loop {
        match send_request().await {
            Err(e) if wait_to_retry_if_offline(&e).await => {}
            result => return result,
        }
    }
}

/// Saves the given changes to the given room's settings, and tells the user how that went.
///
/// This posts a [`RoomSettingsAction::Saved`] with the changes that failed, if any.
pub async fn save_room_settings(room: Room, mut changes: Box<RoomSettingsChanges>) {
    let RoomSettingsChanges { old, new, avatar } = &mut *changes;
    let privacy_settings = room.privacy_settings();
    let mut errors: Vec<(&str, Cow<'static, str>)> = Vec::new();
    let explain = |e: matrix_sdk::Error| {
        error!("Failed to save a setting of room {}: {e:?}", room.room_id());
        explain_matrix_error(&e)
    };
    // Without a connection, each request can take a minute to fail, so we don't send any more of them.
    let is_disconnected = |errors: &[(&str, Cow<'static, str>)]| {
        is_offline() || errors.last().is_some_and(|(_, error)| error == NO_CONNECTION_TEXT)
    };
    /// Sends the request that saves one setting, if the user changed it.
    macro_rules! save {
        ($setting:ident, $name:literal, $request:expr) => {
            if new.$setting != old.$setting && !is_disconnected(&errors) {
                match $request.await {
                    Ok(_) => old.$setting = new.$setting.clone(),
                    Err(e) => errors.push(($name, explain(e))),
                }
            }
        };
    }

    if let Some(avatar_change) = avatar && !is_disconnected(&errors) {
        match save_avatar(&room, avatar_change).await {
            Ok(()) => *avatar = None,
            Err(error) => errors.push(("Avatar", error)),
        }
    }
    save!(name, "Name", room.set_name(new.name.clone()));
    save!(topic, "Topic", room.send_state_event(topic_content_from_markdown(&new.topic)));
    if (&new.main_address, &new.addresses) != (&old.main_address, &old.addresses) && !is_disconnected(&errors) {
        match save_addresses(&room, &old.addresses, new).await {
            Ok(None) => {
                old.main_address.clone_from(&new.main_address);
                old.addresses.clone_from(&new.addresses);
            }
            Ok(Some(taken_address)) => errors.push(("Addresses", format!("{taken_address} is already taken.").into())),
            Err(e) => errors.push(("Addresses", explain(e))),
        }
    }
    save!(join_rule, "Who can join", privacy_settings.update_join_rule(new.join_rule.clone()));
    save!(is_in_room_directory, "Room directory", privacy_settings.update_room_visibility(
        if new.is_in_room_directory == Some(true) { Visibility::Public } else { Visibility::Private }
    ));
    save!(are_guests_allowed, "Guests", room.send_state_event(RoomGuestAccessEventContent::new(
        if new.are_guests_allowed == Some(true) { GuestAccess::CanJoin } else { GuestAccess::Forbidden }
    )));
    save!(history_visibility, "Who can read its history", privacy_settings.update_room_history_visibility(new.history_visibility.clone()));
    save!(is_posting_limited, "Who can post", set_is_posting_limited(&room, new.is_posting_limited));
    save!(is_encrypted, "End-to-end encryption", room.enable_encryption());

    if changes.is_empty() {
        enqueue_popup_notification("Saved the room's settings.", PopupKind::Success, Some(4.0));
    } else if is_disconnected(&errors) {
        enqueue_popup_notification(format!("Couldn't save all of your changes: {NO_CONNECTION_TEXT}"), PopupKind::Error, None);
    } else {
        let errors: Vec<_> = errors.iter().map(|(setting, error)| format!("{setting}: {error}")).collect();
        enqueue_popup_notification(format!("Couldn't save all of your changes.\n\n{}", errors.join("\n")), PopupKind::Error, None);
    }
    Cx::post_action(RoomSettingsAction::Saved { room_id: room.room_id().to_owned(), failed_changes: changes });
}

async fn save_avatar(room: &Room, avatar_change: &AvatarChange) -> Result<(), Cow<'static, str>> {
    let result = match avatar_change {
        AvatarChange::Replace(file_data) => {
            let avatar_url = upload_avatar_image(&room.client(), file_data).await?;
            let mut info = ImageInfo::new();
            info.mimetype = Some(file_data.mime_type.clone());
            info.size = UInt::new(file_data.size);
            room.set_avatar_url(&avatar_url, Some(info)).await
        }
        AvatarChange::Remove => room.remove_avatar().await,
    };
    result.map(drop).map_err(|e| {
        error!("Failed to change the avatar of room {}: {e:?}", room.room_id());
        explain_matrix_error(&e)
    })
}

/// Replaces the given room's addresses with the new ones.
///
/// If one of them is already taken by another room, this returns that address instead.
async fn save_addresses(
    room: &Room,
    old_addresses: &[OwnedRoomAliasId],
    new: &EditableRoomSettings,
) -> matrix_sdk::Result<Option<OwnedRoomAliasId>> {
    let client = room.client();
    let privacy_settings = room.privacy_settings();
    let added_addresses: Vec<_> = new.addresses.iter().filter(|address| !old_addresses.contains(address)).collect();
    for address in &added_addresses {
        // An address that's already in use may still lead to this room, which just didn't list it.
        if !client.is_room_alias_available(address).await?
            && client.resolve_room_alias(address).await?.room_id != room.room_id()
        {
            return Ok(Some(address.to_owned().clone()));
        }
    }
    for address in added_addresses {
        privacy_settings.publish_room_alias_in_room_directory(address).await?;
    }
    let alt_addresses = new.addresses.iter().filter(|address| new.main_address.as_ref() != Some(address)).cloned().collect();
    privacy_settings.update_canonical_alias(new.main_address.clone(), alt_addresses).await?;
    // We can only delete addresses on our own server. Others still lead to the room, but it doesn't list them anymore.
    for address in old_addresses.iter().filter(|address| !new.addresses.contains(address)) {
        if address.server_name() == room.own_user_id().server_name() {
            privacy_settings.remove_room_alias_from_room_directory(address).await?;
        }
    }
    Ok(None)
}
