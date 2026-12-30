#!/bin/bash
## TEST ONLY: runs the comparison with a window manager, which Robrix needs to find out its window's size.
openbox &
sleep 1.5
python .github/lto-test/compare.py "$@"
