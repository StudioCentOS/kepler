import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// What it understood, what it is doing, what it asks. Every text comes from outside: plain text only.
Column {
  id: card
  property var voice: Model.EMPTY
  signal pressed(string command)
  readonly property bool asking: voice.phase === "asking"
  readonly property color ink: Commons.Color.popups.text
  spacing: Style.space(8)

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  component Line: Text {
    width: card.width
    visible: text !== ""
    textFormat: Text.PlainText
    wrapMode: Text.Wrap
    elide: Text.ElideRight
    color: card.ink
    font.family: Style.font.family
    font.pixelSize: Style.font.body
  }

  Item {
    width: parent.width
    height: Math.max(phase.implicitHeight, stop.implicitHeight)
    Rectangle {
      id: dot
      width: Style.space(8); height: width; radius: width / 2
      anchors.verticalCenter: parent.verticalCenter
      color: card.asking ? Commons.Color.urgent : Commons.Color.accent
      SequentialAnimation on opacity {
        running: Model.busy(card.voice) && !card.asking && Style.duration(1) > 0
        loops: Animation.Infinite
        onStopped: dot.opacity = 1
        NumberAnimation { to: 0.3; duration: 700; easing.type: Easing.InOutSine }
        NumberAnimation { to: 1; duration: 700; easing.type: Easing.InOutSine }
      }
    }
    Text {
      id: phase
      anchors { left: dot.right; leftMargin: Style.space(8); verticalCenter: parent.verticalCenter }
      textFormat: Text.PlainText
      text: strings.t(card.voice.phase)
      color: card.ink
      opacity: 0.75
      font.family: Style.font.family
      font.pixelSize: Style.font.body
    }
    Button {
      id: stop
      anchors { right: parent.right; verticalCenter: parent.verticalCenter }
      visible: Model.busy(card.voice) && !card.asking
      bordered: true
      text: strings.t("stop")
      onClicked: card.pressed("stop")
    }
  }

  Line { text: card.voice.heard; font.bold: true; maximumLineCount: 3 }
  Line { visible: text !== "" && !card.asking; text: card.voice.doing; opacity: 0.75; maximumLineCount: 2 }
  Line { visible: text !== "" && !card.asking; text: Model.tail(card.voice.answer, 260); maximumLineCount: 6 }

  Line { text: card.voice.question; maximumLineCount: 4 }
  Line { text: card.voice.detail; opacity: 0.75; font.pixelSize: Style.font.bodySmall; maximumLineCount: 5; wrapMode: Text.WrapAnywhere }
  Row {
    visible: card.asking
    spacing: Style.space(8)
    Button { bordered: true; text: strings.t("yes"); onClicked: card.pressed("yes") }
    Button { bordered: true; text: strings.t("no"); onClicked: card.pressed("no") }
  }
  Line { text: card.voice.problem; color: Commons.Color.urgent; maximumLineCount: 3 }
}
