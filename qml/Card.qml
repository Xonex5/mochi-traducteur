import QtQuick
import qs.island

// The control center card: the two languages and who translates, and a button
// that closes the control center and translates what is selected behind it. A
// click elsewhere opens the page.
Item {
    id: root

    property var payload: null
    readonly property string problem: payload?.problem ?? ""

    implicitHeight: Theme.rowHeight

    Text {
        anchors.left: parent.left
        anchors.right: translate.left
        anchors.rightMargin: Theme.spaceSmall
        anchors.verticalCenter: parent.verticalCenter
        text: root.problem || (root.payload ? `${root.payload.into_spoken} ⇄ ${root.payload.other_spoken}\nwith ${root.payload.engine}` : "")
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        elide: Text.ElideRight
        maximumLineCount: 3
        color: Theme.muted
        font.pixelSize: Theme.textCaption
        font.family: Theme.fontFamily
    }

    Button {
        id: translate

        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        tone: "accent"
        icon: "translate"
        text: "Selection"
        enabled: root.payload !== null && root.problem === ""
        onClicked: Daemon.command("traducteur", "start", [])
    }
}
