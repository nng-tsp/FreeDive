# Bloodshot for FreeDive

This is a local authoring integration for the assistant and FreeDive's visual assets.
It does not add a paid service, background daemon, or renderer to the live assistant.

## Commands (from the FreeDive repository root)

```sh
scripts/setup-bloodshot
scripts/bloodshot help
scripts/bloodshot catalog "PanelSpec" --limit 3 --json
scripts/bloodshot verify freedive_lunar
scripts/bloodshot frame freedive_lunar f60 target/freedive-lunar.png
scripts/bloodshot render freedive_lunar target/freedive-lunar.mp4
```

Output paths are relative to `.tools/bloodshot/`, because Bloodshot resolves its
workspace assets there. The canonical editable film is `freedive_lunar.blood`
in this folder; the bridge copies it into the studio's examples before each command.
The checked-out toolchain and large build products remain in ignored `.tools/`.

The film is a silent four-second moon/orbit loop. It uses no music, external media,
or nondeterministic state. All motion derives from the requested frame timestamp.

## Versions and requirements

- Bloodshot dev revision: `d6b6e12f60047de4d49b16e6f19fad0795b903d5`
- Blood compiler: upstream-pinned `0.0.23`; installed by its checksum-verifying setup.
- wgpu-native: `29.0.1.1`, verified against the SHA-256 from its official release.
- Linux x86_64-v3, Clang with C23 support, glslc, FFmpeg and native development
  libraries as listed in `.tools/bloodshot/docs/setup.md`.

Setup does not update the system or use sudo. It leaves a checkout with a different
revision untouched. Upgrades should be explicit and revalidate the film and exports.

## Headless software rendering

Normal runs use the machine's available Vulkan driver. If the assistant's sandbox
cannot access `/dev/dri`, a local Mesa software driver can be used for previewing:

```sh
BLOODSHOT_SOFTWARE=1 scripts/bloodshot frame freedive_lunar f60 target/freedive-lunar.png
```

That opt-in expects an extracted, verified distro `vulkan-swrast` package under
`.tools/software-vulkan` and its native dependencies. It affects only the command's
environment. It neither replaces system drivers nor changes FreeDive's GPU settings.
Rendering in software can be slower; use small stills before exporting video.

## Agent access

The assistant can invoke these commands directly through its existing terminal
access to this project. No additional API key or MCP server is required. Authoring
instructions live in `AGENTS.md` here and in the upstream Bloodshot skill.

## FreeDive UI integration

Lunar Home's decorative artwork uses `lunar-orbit.rgba`, exported from this film:
48 transparent frames at 240×120 and 12 fps. The desktop uploads a single texture
lazily and updates it only while the artwork is visible. **Reduce motion** freezes
frame zero; the Appearance preview also stays still. Classic UI is unchanged.
There is no video decoder, subprocess or Bloodshot installation required by the
built desktop binary. The embedded frame data adds approximately 5.3 MiB.

```sh
# Set BLOODSHOT_SOFTWARE=1 only when using the headless software driver.
scripts/render-lunar-art
cargo build --release --locked -p freedive --manifest-path clients/Cargo.toml
```

This regenerates the MP4, poster and raw UI frames, validates the frame-buffer size,
and only then replaces the existing assets. The MP4 is also a standalone preview
for the intro/visual direction; it does not replace the existing startup sequence.

Validation on this environment: film verification passed across 240 frames;
4-second 960×540/24fps MP4 rendered with no audio stream; sampled frames and the
transparent UI crop were inspected. FreeDive's 19 tests passed. Full Bloodshot
`check` reached its DAG prefix stage but failed because the sandbox's `/tmp/.git`
causes its temporary compiler cache to be classified as inside a checkout. This
is not a passed upstream full-suite run; retry that gate outside this sandbox.
