# Kepler Voice for Omarchy

One line at the bottom of the screen while you talk: it hears, it understood, it asks for a yes. It never takes the
keyboard, and it leaves when the answer was said. The icon in the bar opens the console: the conversation, a line to
write, Stop. Right click closes the microphone.

```bash
install -Dm644 kepler-voice.service ~/.config/systemd/user/kepler-voice.service
systemctl --user enable --now kepler-voice.service
ln -sfn "$PWD" ~/.config/omarchy/plugins/autcir.kepler-voice
omarchy-shell shell rescanPlugins && omarchy plugin enable autcir.kepler-voice
```

One key, in `~/.config/hypr/bindings.lua`: `o.bind("F8", "Talk", "~/.local/bin/kepler-voice tap")`.

Tests: `node --test tests/`. The program is [`crates/voice`](../../../crates/voice).
