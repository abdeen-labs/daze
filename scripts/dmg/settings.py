# dmgbuild settings for the disk image that scripts/publish-release.sh makes: Daze beside a link to
# Applications, over the picture that draw-background.swift draws. dmgbuild finds background@2x.png
# by itself. `defines` holds the values passed with -D.

import os.path

app = defines["app"]
background = defines["background"]

format = "ULMO"
filesystem = "HFS+"

files = [app]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(app, "Contents/Resources/AppIcon.icns")

# Title bar included. The icons' positions are their centers, as in draw-background.swift. For people
# who show hidden files, the volume's own files sit below the window's content.
window_rect = ((400, 380), (660, 416))
icon_size = 128
text_size = 13
icon_locations = {
    os.path.basename(app): (180, 240),
    "Applications": (480, 240),
    ".background.tiff": (180, 700),
    ".VolumeIcon.icns": (480, 700),
}
