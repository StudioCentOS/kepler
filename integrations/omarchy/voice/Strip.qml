import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// One line at the bottom of the screen, where dictation has its own: it hears, it understood, it asks.
Rectangle {
  id: strip
  property var voice: Model.EMPTY
  property var levels: []
  property real time: 0
  signal pressed(string command)

  // Keeps the last words while it fades away.
  readonly property var now: Model.strip(voice)
  property var shown: now
  onNowChanged: if (now.kind !== "") shown = now
  readonly property bool asking: shown.kind === "asking"
  readonly property color ink: Commons.Color.popups.text
  readonly property color tint: asking ? Commons.Color.urgent : Commons.Color.accent

  implicitWidth: Style.space(asking ? 560 : 400)
  implicitHeight: Math.max(Style.space(60), words.implicitHeight + Style.space(24))
  radius: Math.min(Style.cornerRadius, height / 2)
  color: Qt.alpha(Commons.Color.popups.background, 0.97)
  border { width: Math.max(1, Style.space(2)); color: Commons.Color.popups.border }
  Behavior on implicitWidth { NumberAnimation { duration: Style.duration(180); easing.type: Easing.OutCubic } }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }
  NumberAnimation on time {
    running: strip.visible && (strip.shown.kind === "speaking" || strip.shown.kind === "working") && Style.duration(1) > 0
    from: 0; to: 2 * Math.PI; duration: 1400; loops: Animation.Infinite
  }

  Row {
    id: bars
    readonly property int count: strip.shown.kind === "listening" ? 24 : 7
    anchors { left: parent.left; leftMargin: Style.space(20); verticalCenter: parent.verticalCenter }
    height: Style.space(30)
    spacing: Style.space(3)
    Repeater {
      model: bars.count
      Rectangle {
        required property int index
        readonly property real level: strip.shown.kind === "listening" ? strip.levels[strip.levels.length - bars.count + index] || 0
          : strip.shown.kind === "speaking" ? 0.35 + 0.35 * Math.sin(strip.time * 2 + index * 0.9) * Math.cos(strip.time + index)
          : strip.shown.kind === "working" ? 0.12 + 0.28 * Math.max(0, Math.sin(strip.time - index * 0.55))
          : 0.12
        anchors.verticalCenter: parent.verticalCenter
        width: Style.space(3); radius: width / 2
        height: Math.max(width, bars.height * level)
        color: strip.tint
        opacity: 0.55 + 0.45 * level
        Behavior on height { enabled: strip.shown.kind === "listening"; NumberAnimation { duration: Style.duration(60) } }
      }
    }
  }

  Text {
    id: words
    anchors { left: bars.right; leftMargin: Style.space(16); right: buttons.visible ? buttons.left : parent.right; rightMargin: Style.space(20); verticalCenter: parent.verticalCenter }
    textFormat: Text.PlainText
    text: strip.shown.kind === "listening" ? strings.t("listening") : strip.shown.text
    color: strip.ink
    opacity: strip.shown.kind === "listening" ? 0.7 : 1
    wrapMode: Text.Wrap
    elide: Text.ElideRight
    maximumLineCount: strip.asking ? 3 : 2
    font.family: Style.font.family
    font.pixelSize: Style.font.body
  }

  Row {
    id: buttons
    visible: strip.asking
    anchors { right: parent.right; rightMargin: Style.space(16); verticalCenter: parent.verticalCenter }
    spacing: Style.space(8)
    Button { bordered: true; text: strings.t("yes"); onClicked: strip.pressed("yes") }
    Button { bordered: true; text: strings.t("no"); onClicked: strip.pressed("no") }
  }
}
