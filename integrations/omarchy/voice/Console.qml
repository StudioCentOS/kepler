import QtQuick
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// The whole conversation, a line to write, and the switches. Every text comes from outside: plain text only.
Column {
  id: card
  property var voice: Model.EMPTY
  property var past: []
  property real most: Style.space(420)
  signal pressed(string command)
  signal written(string text)
  readonly property bool asking: voice.phase === "asking"
  readonly property bool off: voice.phase === "off"
  readonly property var talk: Model.talk(past, voice)
  readonly property color ink: Commons.Color.popups.text
  spacing: Style.space(12)

  function ready() { line.forceActiveFocus(); list.positionViewAtEnd() }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  component Words: Text {
    visible: text !== ""
    textFormat: Text.PlainText
    wrapMode: Text.Wrap
    color: card.ink
    font.family: Style.font.family
    font.pixelSize: Style.font.body
  }

  Item {
    width: parent.width
    height: Math.max(title.implicitHeight, switches.implicitHeight)
    Words {
      id: title
      anchors { left: parent.left; right: switches.left; rightMargin: Style.space(8); verticalCenter: parent.verticalCenter }
      text: strings.t(card.off ? "off" : card.voice.muted ? "muted" : card.voice.speaking ? "speaking" : card.voice.phase)
      font.bold: true
      elide: Text.ElideRight; maximumLineCount: 1
    }
    Row {
      id: switches
      anchors { right: parent.right; verticalCenter: parent.verticalCenter }
      spacing: Style.space(8)
      Button { visible: Model.busy(card.voice); bordered: true; text: strings.t("stop"); onClicked: card.pressed("stop") }
      Button {
        bordered: true
        text: strings.t(card.off ? "start" : card.voice.muted ? "unmute" : "mute")
        onClicked: card.pressed(card.off ? "start" : card.voice.muted ? "unmute" : "mute")
      }
    }
  }

  ListView {
    id: list
    width: parent.width
    height: Math.min(card.most, Math.max(contentHeight, Style.space(60)))
    clip: true
    spacing: Style.space(14)
    boundsBehavior: Flickable.StopAtBounds
    model: card.talk
    onCountChanged: Qt.callLater(positionViewAtEnd)
    onContentHeightChanged: if (Model.busy(card.voice)) Qt.callLater(positionViewAtEnd)
    delegate: Column {
      required property var modelData
      width: list.width
      spacing: Style.space(4)
      Words { width: parent.width; text: parent.modelData.heard; color: Commons.Color.accent }
      Words { width: parent.width; text: parent.modelData.answer }
    }
    Words {
      anchors.fill: parent
      visible: list.count === 0
      verticalAlignment: Text.AlignVCenter
      opacity: 0.7
      text: strings.t("empty")
    }
  }

  Words { width: parent.width; visible: text !== "" && !card.asking; text: card.voice.doing; opacity: 0.7; elide: Text.ElideRight; maximumLineCount: 2 }
  Words { width: parent.width; text: card.voice.question; font.bold: true }
  Words { width: parent.width; text: card.voice.detail; opacity: 0.7; font.pixelSize: Style.font.bodySmall; wrapMode: Text.WrapAnywhere; elide: Text.ElideRight; maximumLineCount: 6 }
  Row {
    visible: card.asking
    spacing: Style.space(8)
    Button { bordered: true; text: strings.t("yes"); onClicked: card.pressed("yes") }
    Button { bordered: true; text: strings.t("no"); onClicked: card.pressed("no") }
  }
  Words { width: parent.width; text: card.voice.problem; color: Commons.Color.urgent; elide: Text.ElideRight; maximumLineCount: 3 }

  TextField {
    id: line
    width: parent.width
    enabled: !card.off
    placeholderText: strings.t("write")
    maximumLength: 4000
    onAccepted: if (text.trim() !== "") { card.written(text.trim()); text = "" }
  }
}
