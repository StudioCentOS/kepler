import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// The face of the kepler-voice service: a click talks or stops, a right click closes the microphone.
BarWidget {
  id: root
  moduleName: "autcir.kepler-voice"
  property var voice: Model.EMPTY
  readonly property bool busy: Model.busy(voice)
  readonly property string program: Quickshell.env("HOME") + "/.local/bin/kepler-voice"
  // Stays a moment after the end, to be read.
  property bool shown: false

  implicitWidth: vertical ? barSize : button.implicitWidth
  implicitHeight: vertical ? button.implicitHeight : barSize

  function send(command) { Quickshell.execDetached([program, command]) }
  function open() { send("tap") }
  function close() { shown = false }
  readonly property bool opened: shown
  onBusyChanged: if (busy) { goodbye.stop(); shown = true } else goodbye.restart()

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }
  Timer { id: goodbye; interval: 4000; onTriggered: root.shown = false }

  Process {
    id: watch
    command: [root.program, "watch"]
    running: true
    stdout: SplitParser { onRead: line => root.voice = Model.parse(line, root.voice) }
    onExited: { root.voice = Model.EMPTY; again.restart() }
  }
  Timer { id: again; interval: 3000; onTriggered: watch.running = true }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.voice.phase === "off" || root.voice.muted ? "\u{F036D}" : "\u{F036C}"
    active: root.busy
    activeColor: Commons.Color.accent
    tooltipText: root.shown ? "" : strings.t(root.voice.phase === "off" ? "off" : root.voice.muted ? "muted" : root.voice.phase)
    onPressed: which => {
      if (root.voice.phase === "off") Quickshell.execDetached(["systemctl", "--user", "start", "kepler-voice.service"])
      else if (which === Qt.RightButton) root.send(root.voice.muted ? "unmute" : "mute")
      else root.send("tap")
    }
  }

  // A layer that never takes the keyboard: one goes on typing while it answers.
  PanelWindow {
    id: layer
    screen: root.bar ? root.bar.screen : null
    visible: root.shown || body.opacity > 0
    anchors.top: true
    margins.top: Style.space(8)
    implicitWidth: Style.space(420)
    implicitHeight: body.height
    color: "transparent"
    WlrLayershell.namespace: "kepler-voice"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    Rectangle {
      id: body
      width: parent.width
      height: card.implicitHeight + Style.space(28)
      radius: Style.cornerRadius
      color: Commons.Color.popups.background
      border { width: 1; color: Commons.Color.popups.border }
      opacity: root.shown ? 1 : 0
      Behavior on opacity { NumberAnimation { duration: Style.duration(root.shown ? 180 : 120); easing.type: Easing.OutCubic } }
      Card {
        id: card
        x: Style.space(14); y: Style.space(14)
        width: parent.width - Style.space(28)
        voice: root.voice
        onPressed: command => root.send(command)
      }
    }
  }
}
