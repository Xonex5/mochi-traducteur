pragma ComponentBehavior: Bound

import QtQuick
import qs.island

// The control center page: what you type on the left, its translation on the
// right. Enter translates, Shift+Enter starts a new line. The languages are
// buttons above that open the list.
Item {
    id: root

    property var payload: null
    readonly property var page: payload?.page ?? ({})
    readonly property bool working: page.working === true
    // What the page shows: "text", or the list for the "from", the "into" or the
    // "other" language.
    property string view: "text"
    // The translation is of this text; the one typed since isn't translated.
    readonly property bool fresh: page.text !== undefined && edit.text.trim() === (page.source ?? "").trim()
    readonly property int bodyHeight: 280
    readonly property var choices: {
        const languages = payload?.available ?? [];
        return view === "from" ? [{
                code: "",
                title: "Detect it"
            }, ...languages] : languages;
    }

    implicitWidth: 720
    implicitHeight: head.height + Theme.spaceMedium + bodyHeight + Theme.spaceMedium + foot.height

    Component.onCompleted: {
        edit.text = page.source ?? "";
        edit.cursorPosition = edit.length;
        Qt.callLater(() => edit.forceActiveFocus());
    }

    function translate(): void {
        Daemon.command("traducteur", "page", edit.text.trim() === "" ? [] : [edit.text]);
    }

    function show(view: string): void {
        root.view = root.view === view ? "text" : view;
        Qt.callLater(() => edit.forceActiveFocus());
    }

    function pick(code: string): void {
        Daemon.command("traducteur", root.view, code === "" ? [] : [code]);
        if (edit.text.trim() !== "")
            translate();
        show("text");
    }

    // A language, and an arrow that says it opens a list.
    component Language: Button {
        id: language

        property string opens: ""

        icon: root.view === opens ? "expand_less" : "expand_more"
        tone: root.view === opens ? "accent" : "neutral"
        onClicked: root.show(opens)
    }

    component Caption: Text {
        textFormat: Text.PlainText
        color: Theme.muted
        font.pixelSize: Theme.textCaption
        font.family: Theme.fontFamily
    }

    Item {
        id: head

        width: parent.width
        height: Theme.controlHeight

        Row {
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.spaceSmall

            Caption {
                anchors.verticalCenter: parent.verticalCenter
                text: "From"
            }

            Language {
                opens: "from"
                text: root.payload?.from_title ?? "Detect it"
            }

            Caption {
                anchors.verticalCenter: parent.verticalCenter
                text: "into"
            }

            Language {
                opens: "into"
                text: root.payload?.into_title ?? ""
            }

            Caption {
                anchors.verticalCenter: parent.verticalCenter
                text: `or, from ${root.payload?.into_spoken ?? ""}, into`
            }

            Language {
                opens: "other"
                text: root.payload?.other_title ?? ""
            }
        }
    }

    Row {
        id: body

        anchors.top: head.bottom
        anchors.topMargin: Theme.spaceMedium
        width: parent.width
        height: root.bodyHeight
        visible: root.view === "text"
        spacing: Theme.spaceMedium

        Rectangle {
            width: (parent.width - parent.spacing) / 2
            height: parent.height
            radius: Theme.radiusField
            color: Theme.surface

            Flickable {
                id: writing

                anchors.fill: parent
                anchors.margins: Theme.spaceMedium
                contentHeight: edit.height
                clip: true
                boundsBehavior: Flickable.StopAtBounds

                ScrollFade {
                    view: writing
                }

                WheelScroll {
                    view: writing
                }

                TextEdit {
                    id: edit

                    width: writing.width
                    // All of the pane takes clicks, not only the lines written.
                    height: Math.max(implicitHeight, writing.height)
                    wrapMode: TextEdit.Wrap
                    textFormat: TextEdit.PlainText
                    selectByMouse: true
                    color: Theme.foreground
                    selectionColor: Theme.accent
                    font.pixelSize: Theme.textBody
                    font.family: Theme.fontFamily
                    Keys.onReturnPressed: event => {
                        if (event.modifiers & Qt.ShiftModifier)
                            event.accepted = false;
                        else
                            root.translate();
                    }
                    Keys.onEnterPressed: root.translate()
                    onCursorRectangleChanged: {
                        // Keeps the cursor in view while typing past the bottom.
                        if (cursorRectangle.y + cursorRectangle.height > writing.contentY + writing.height)
                            writing.contentY = cursorRectangle.y + cursorRectangle.height - writing.height;
                        else if (cursorRectangle.y < writing.contentY)
                            writing.contentY = cursorRectangle.y;
                    }

                    Text {
                        visible: edit.text === ""
                        text: "Type or paste a text, then press Enter"
                        color: Theme.muted
                        font: edit.font
                    }
                }
            }
        }

        Rectangle {
            width: (parent.width - parent.spacing) / 2
            height: parent.height
            radius: Theme.radiusField
            color: Theme.surface

            EdgeLight {
                radius: parent.radius
                working: root.working
            }

            Flickable {
                id: reading

                anchors.fill: parent
                anchors.margins: Theme.spaceMedium
                contentHeight: translation.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds

                ScrollFade {
                    view: reading
                }

                WheelScroll {
                    view: reading
                }

                TextEdit {
                    id: translation

                    width: reading.width
                    readOnly: true
                    selectByMouse: true
                    wrapMode: TextEdit.Wrap
                    textFormat: TextEdit.PlainText
                    text: root.working ? root.page.step ?? "Translating…" : root.page.error ?? root.page.text ?? ""
                    color: root.page.error ? Theme.danger : root.fresh ? Theme.foreground : Theme.muted
                    selectionColor: Theme.accent
                    font.pixelSize: Theme.textBody
                    font.family: Theme.fontFamily
                }
            }
        }
    }

    // The languages, for "from", "into" or "other".
    Grid {
        id: grid

        readonly property int perColumn: Math.ceil(root.choices.length / columns)

        anchors.fill: body
        visible: root.view !== "text"
        columns: 5
        flow: Grid.TopToBottom
        rows: perColumn

        Repeater {
            model: grid.visible ? root.choices : []

            Rectangle {
                id: choice

                required property var modelData
                readonly property bool current: modelData.code === root.payload?.[root.view]

                width: grid.width / grid.columns
                height: grid.height / grid.perColumn
                radius: Theme.radiusControl
                color: area.containsMouse ? Theme.highlight : current ? Theme.raised : "transparent"

                Text {
                    anchors.left: parent.left
                    anchors.leftMargin: Theme.spaceSmall
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.spaceSmall
                    anchors.verticalCenter: parent.verticalCenter
                    text: choice.modelData.title
                    elide: Text.ElideRight
                    color: choice.current ? Theme.accent : Theme.foreground
                    font.pixelSize: Theme.textBody
                    font.family: Theme.fontFamily
                    font.weight: choice.current ? Theme.weightTitle : Theme.weightBody
                }

                MouseArea {
                    id: area

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.pick(choice.modelData.code)
                }
            }
        }
    }

    Item {
        id: foot

        anchors.bottom: parent.bottom
        width: parent.width
        height: Theme.controlHeight

        Caption {
            anchors.left: parent.left
            anchors.right: actions.left
            anchors.rightMargin: Theme.spaceMedium
            anchors.verticalCenter: parent.verticalCenter
            elide: Text.ElideRight
            color: root.payload?.problem ? Theme.danger : Theme.muted
            text: {
                if (root.payload?.problem)
                    return root.payload.problem;
                if (root.page.text !== undefined)
                    return `${root.page.from ? `${root.page.from} → ` : ""}${root.page.into}, ${root.page.engine}`;
                return root.payload ? `Translates ${root.payload.engine}` : "";
            }
        }

        Row {
            id: actions

            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.spaceSmall

            Button {
                visible: edit.text !== "" && root.view === "text"
                tone: "ghost"
                text: "Clear"
                onClicked: {
                    edit.text = "";
                    root.translate();
                    edit.forceActiveFocus();
                }
            }

            Button {
                visible: root.page.text !== undefined && !root.working
                icon: copied.running ? "check" : "copy"
                text: copied.running ? "Copied" : "Copy"
                onClicked: {
                    Daemon.command("traducteur", "copy", ["page"]);
                    copied.restart();
                }

                Timer {
                    id: copied

                    interval: 1500
                }
            }

            Button {
                visible: root.view === "text"
                tone: "accent"
                icon: "translate"
                text: "Translate"
                enabled: edit.text.trim() !== "" && !root.payload?.problem
                onClicked: root.translate()
            }
        }
    }
}
