# Desktop UI

- Build new desktop UI in `src-rune/` with Rune. Keep its dependency and workspace patches pinned to the same revision.
- Follow tasteskill for hierarchy, useful interface copy, and purposeful motion. Use a pure-black canvas with flat grayscale surfaces. Reserve color for bot identities and functional status cues.
- Use spacing and typography for hierarchy. Avoid glow, drop shadows, gradients, and outline borders on panels and controls. Keep keyboard focus visible through a clear change in the control's fill or highlight.
- Use Rune motion for responsive controls and purposeful transitions. Honor the desktop and system reduced-motion settings.
- Keep repository management, automation toggles, provider configuration, and appearance controls in Settings.
- Check key screens with Rune's headless PNG snapshots and interaction tests. See the root README for the launch command.
