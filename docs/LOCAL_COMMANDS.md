# Offline shortcuts

`make build` places the Rust router, `libfreedive_local.so`, beside
`freedive-linux`. Restart Free Dive after updating either file. The GUI
loads the router through the Python brain. If it is missing, the original
Python shortcuts still work. Run `make test-python` after building to check
the native integration.

Try these phrases with the microphone on.

| Say | Effect |
| --- | --- |
| Hey Free Dive, jump to workspace number two | Switch to workspace 2 |
| Focus monitor left | Follow the Niri Mod+Shift+Left binding |
| Launch the terminal | Focus a matching terminal or launch one |
| Go to tab three | Select browser tab 3 |
| Switch to the last tab | Select the last browser tab |
| Bring back closed tab | Reopen a closed browser tab |
| Set volume to 35 percent | Set the PipeWire output level using wpctl |
| Brightness 70% | Set brightness with brightnessctl on supported displays |
| Skip song | Advance playback using playerctl |

Tab numbers 1–8 use Ctrl+1 through Ctrl+8. Ctrl+9 always means last.
The numbered shortcuts require a recognized browser. Niri shortcuts
follow your configured bindings. Brightness accepts 5–100%, volume 0–100%.

Matches still go through the normal permission checks. Unmatched requests
can reach the selected planner. Local shortcuts alone do not disable cloud
providers or screen capture.
