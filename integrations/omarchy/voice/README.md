# Kepler Voice for Omarchy

An icon in the bar and a small card: what was understood, what is being done, the question when a yes is needed, and
Stop. The card never takes the keyboard. Click the icon to talk or stop, right click to close the microphone.

```bash
install -Dm644 kepler-voice.service ~/.config/systemd/user/kepler-voice.service
systemctl --user enable --now kepler-voice.service
ln -sfn "$PWD" ~/.config/omarchy/plugins/autcir.kepler-voice
omarchy-shell shell rescanPlugins && omarchy plugin enable autcir.kepler-voice
```

One key, in `~/.config/hypr/bindings.lua`: `o.bind("F8", "Talk", "~/.local/bin/kepler-voice tap")`.

Tests: `node --test tests/`. The program is [`crates/voice`](../../../crates/voice).
