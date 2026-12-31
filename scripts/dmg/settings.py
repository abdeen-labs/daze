# dmgbuild settings for the disk image that scripts/publish-release.sh makes: Daze beside a link to
# Applications, with an arrow between them. `defines` holds the values passed with -D.

import os.path

app = defines["app"]

format = "ULMO"
filesystem = "HFS+"

files = [app]
symlinks = {"Applications": "/Applications"}
background = "builtin-arrow"

window_rect = ((400, 380), (640, 312))
icon_size = 128
text_size = 13
icon_locations = {os.path.basename(app): (140, 120), "Applications": (500, 120)}
