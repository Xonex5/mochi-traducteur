import QtQuick
import qs.island

// A translation on the island: the languages and who translated, the text, and
// buttons to copy it or open it on the page. It says "Translating…" before, and
// what went wrong when there's no translation.
Item {
    id: root

    property var payload: ({})
    readonly property bool working: payload.working === true
    readonly property bool copied: payload.copied === true
    readonly property string error: payload.error ?? ""
    readonly property bool done: !working && error === ""
    // The most of the text to show; more scrolls.
    readonly property int tallest: 220

    implicitWidth: done ? 480 : line.implicitWidth + Theme.padding * 2
    implicitHeight: done ? column.height + Theme.padding * 2 : 40

    EdgeLight {
        radius: Theme.radiusSurface
        working: root.working
    }

    // Translating, or what went wrong.
    Row {
        id: line

        anchors.centerIn: parent
        visible: !root.done
        spacing: Theme.spaceSmall

        Symbol {
            anchors.verticalCenter: parent.verticalCenter
            name: root.error ? "error" : "translate"
            size: 18
            color: root.error ? Theme.danger : Theme.muted
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, 520)
            text: root.error || "Translating…"
            textFormat: Text.PlainText
            elide: Text.ElideRight
            maximumLineCount: 1
            color: Theme.foreground
            font.pixelSize: Theme.textBody
            font.family: Theme.fontFamily
            font.weight: Theme.weightLabel
        }
    }

    Column {
        id: column

        x: Theme.padding
        y: Theme.padding
        width: root.width - Theme.padding * 2
        visible: root.done
        spacing: Theme.spaceSmall

        Item {
            width: parent.width
            height: Theme.controlHeight

            Text {
                anchors.left: parent.left
                anchors.right: buttons.left
                anchors.rightMargin: Theme.spaceSmall
                anchors.verticalCenter: parent.verticalCenter
                text: `${root.payload.from ? `${root.payload.from} → ` : ""}${root.payload.into ?? ""} · ${root.payload.engine ?? ""}`
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: Theme.muted
                font.pixelSize: Theme.textCaption
                font.family: Theme.fontFamily
            }

            Row {
                id: buttons

                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.spaceSmall

                Button {
                    tone: "ghost"
                    icon: "edit"
                    text: "Edit"
                    onClicked: Daemon.command("traducteur", "expand", [])
                }

                Button {
                    tone: "accent"
                    icon: root.copied ? "check" : "copy"
                    text: root.copied ? "Copied" : "Copy"
                    onClicked: Daemon.command("traducteur", "copy", ["island"])
                }
            }
        }

        Flickable {
            id: scroll

            width: parent.width
            height: Math.min(text.implicitHeight, root.tallest)
            contentHeight: text.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            ScrollFade {
                view: scroll
            }

            WheelScroll {
                view: scroll
            }

            Text {
                id: text

                width: scroll.width
                text: root.payload.text ?? ""
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.foreground
                font.pixelSize: Theme.textBody
                font.family: Theme.fontFamily
            }
        }

        // Why it wasn't DeepL.
        Text {
            width: parent.width
            visible: text !== ""
            text: root.payload.note ?? ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.muted
            font.pixelSize: Theme.textCaption
            font.family: Theme.fontFamily
        }
    }
}
