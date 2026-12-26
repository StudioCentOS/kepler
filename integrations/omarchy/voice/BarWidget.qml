import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// The face of the kepler-voice service. Talking shows one line at the bottom of the screen; the click on the
// icon opens the console. The right click closes the microphone.
BarWidget {
  id: root
  moduleName: "autcir.kepler-voice"
  property var voice: Model.EMPTY
  property var past: []
  property var levels: []
  property bool consoleOpen: false
  readonly property bool opened: consoleOpen
  readonly property bool off: voice.phase === "off"
  // One bar for each screen: the line shows only on the one in use.
  readonly property var barScreen: button.QsWindow.window ? button.QsWindow.window.screen : null
  readonly property bool here: barScreen !== null && Hyprland.focusedMonitor !== null && Hyprland.focusedMonitor.name === barScreen.name
  readonly property bool talking: here && !consoleOpen && Model.strip(voice).kind !== ""
  readonly property string program: Quickshell.env("HOME") + "/.local/bin/kepler-voice"

  implicitWidth: vertical ? barSize : button.implicitWidth
  implicitHeight: vertical ? button.implicitHeight : barSize

  function send(command) {
    if (command === "start") Quickshell.execDetached(["systemctl", "--user", "start", "kepler-voice.service"])
    else Quickshell.execDetached([program, command])
  }
  function open() { consoleOpen = true; Qt.callLater(face.ready) }
  function close() { consoleOpen = false }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  Process {
    id: watch
    command: [root.program, "watch"]
    running: true
    stdout: SplitParser {
      onRead: line => {
        var found = Model.read(line)
        if (found.level !== undefined) root.levels = Model.pushed(root.levels, found.level, 24)
        else if (found.past) root.past = found.past
        else if (found.state) {
          if (found.state.phase !== "listening") root.levels = []
          root.voice = found.state
        }
      }
    }
    onExited: { root.voice = Model.EMPTY; again.restart() }
  }
  Timer { id: again; interval: 3000; onTriggered: watch.running = true }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.off || root.voice.muted ? "\u{F036D}" : "\u{F036C}"
    active: Model.busy(root.voice) || root.consoleOpen
    activeColor: root.voice.phase === "asking" ? Commons.Color.urgent : Commons.Color.accent
    tooltipText: root.consoleOpen ? "" : strings.t(root.off ? "off" : root.voice.muted ? "muted" : root.voice.phase)
    onPressed: which => {
      if (which === Qt.RightButton && !root.off) root.send(root.voice.muted ? "unmute" : "mute")
      else if (root.consoleOpen) root.close()
      else root.open()
    }
  }

  PopupCard {
    id: popup
    anchorItem: button
    bar: root.bar
    owner: root
    open: root.consoleOpen
    contentWidth: popup.fittedContentWidth(Style.space(480))
    contentHeight: popup.fittedContentHeight(face.implicitHeight)
    Console {
      id: face
      width: parent.width
      voice: root.voice
      past: root.past
      onPressed: command => root.send(command)
      onWritten: text => Quickshell.execDetached([root.program, "ask", text])
    }
  }

  // A layer that never takes the keyboard: one goes on typing while it answers.
  PanelWindow {
    id: layer
    screen: root.barScreen || Quickshell.screens[0]
    visible: root.talking || strip.opacity > 0
    anchors.bottom: true
    margins.bottom: Math.max(Style.space(24), Math.round((screen ? screen.height : 1080) * 0.15) - implicitHeight)
    implicitWidth: Style.space(580)
    implicitHeight: strip.implicitHeight
    exclusionMode: ExclusionMode.Ignore
    color: "transparent"
    mask: Region { item: strip }
    WlrLayershell.namespace: "kepler-voice"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    Strip {
      id: strip
      anchors.centerIn: parent
      width: implicitWidth
      height: implicitHeight
      voice: root.voice
      levels: root.levels
      opacity: root.talking ? 1 : 0
      scale: root.talking ? 1 : 0.97
      Behavior on opacity { NumberAnimation { duration: Style.duration(root.talking ? 180 : 120); easing.type: Easing.OutCubic } }
      Behavior on scale { NumberAnimation { duration: Style.duration(180); easing.type: Easing.OutCubic } }
      onPressed: command => root.send(command)
    }
  }
}
