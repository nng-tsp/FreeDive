# FreeDive visual authoring

Use the project-local Bloodshot bridge at `scripts/bloodshot` from the repository root.
Read `.tools/bloodshot/skills/bloodshot/SKILL.md` before authoring a film. If missing,
run `scripts/setup-bloodshot`. The external checkout is pinned and ignored by Git.
Keep canonical FreeDive film source here; the bridge stages it into the checkout.

- The initial film is `freedive_lunar`, a silent, deterministic four-second loop.
- Preserve silence unless audio is explicitly requested.
- Verify the film, inspect stills, then render. Do not claim playback review from stills alone.
- Bloodshot is an offline asset tool. Never spawn it from FreeDive's UI event loop.
- Preserve reduced-motion behavior and existing controls when integrating assets.
- Do not edit upstream engine code or overwrite unrelated user changes to FreeDive.
