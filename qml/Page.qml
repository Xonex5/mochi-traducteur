pragma ComponentBehavior: Bound

import QtQuick
import qs.island

// The control center page: what you type on the left, its translation on the
// right. Enter translates, Shift+Enter starts a new line. The two languages are
// buttons above that open the list; the key opens where the DeepL key goes.
Item {
    id: root

    property var payload: null
    readonly property var page: payload?.page ?? ({})
    readonly property bool working: page.working === true
    readonly property bool deepl: payload?.key === true
    readonly property var usage: payload?.usage ?? null
    // What the page shows: "text", the list for the "into" or the "other"
    // language, or the "key".
    property string view: "text"
    // The translation is of this text; the one typed since isn't translated.
    readonly property bool fresh: page.text !== undefined && edit.text.trim() === (page.source ?? "").trim()
    readonly property int bodyHeight: 280
    readonly property bool checking: payload?.checking === true

    // A key that works closes the view it was typed in.
    onCheckingChanged: {
        if (checking || view !== "key" || !deepl || payload?.key_problem)
            return;
        key.text = "";
        show("text");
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
        Qt.callLater(() => (root.view === "key" ? key : edit).forceActiveFocus());
    }

    function pick(code: string): void {
        Daemon.command("traducteur", root.view, [code]);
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
                text: "Into"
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

        Button {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            tone: root.view === "key" ? "accent" : "ghost"
            icon: "key"
            text: root.deepl ? "DeepL key" : "Add a DeepL key"
            onClicked: root.show("key")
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
                    text: root.working ? "Translating…" : root.page.error ?? root.page.text ?? ""
                    color: root.page.error ? Theme.danger : root.fresh ? Theme.foreground : Theme.muted
                    selectionColor: Theme.accent
                    font.pixelSize: Theme.textBody
                    font.family: Theme.fontFamily
                }
            }
        }
    }

    // The languages, for "into" or "other".
    Grid {
        id: grid

        readonly property int perColumn: Math.ceil((root.payload?.available ?? []).length / columns)

        anchors.fill: body
        visible: root.view === "into" || root.view === "other"
        columns: 4
        flow: Grid.TopToBottom
        rows: perColumn

        Repeater {
            model: grid.visible ? root.payload?.available ?? [] : []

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

    // The DeepL key.
    Column {
        anchors.left: body.left
        anchors.right: body.right
        anchors.verticalCenter: body.verticalCenter
        visible: root.view === "key"
        spacing: Theme.spaceMedium

        Text {
            width: parent.width
            text: root.deepl ? "DeepL has your key. Paste another one here to replace it." : "Paste your DeepL API key. Without one, Claude Code translates."
            wrapMode: Text.Wrap
            color: Theme.foreground
            font.pixelSize: Theme.textBody
            font.family: Theme.fontFamily
        }

        Row {
            width: parent.width
            spacing: Theme.spaceSmall

            Rectangle {
                width: parent.width - save.width - parent.spacing
                height: Theme.controlHeight
                radius: height / 2
                color: Theme.surface

                TextInput {
                    id: key

                    anchors.left: parent.left
                    anchors.leftMargin: Theme.spaceMedium
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.spaceMedium
                    anchors.verticalCenter: parent.verticalCenter
                    echoMode: TextInput.Password
                    selectByMouse: true
                    color: Theme.foreground
                    selectionColor: Theme.accent
                    font.pixelSize: Theme.textBody
                    font.family: Theme.fontFamily
                    clip: true
                    onAccepted: save.clicked()
                }
            }

            Button {
                id: save

                height: Theme.controlHeight
                tone: "accent"
                text: root.checking ? "Checking…" : "Save"
                enabled: key.text.trim() !== "" && !root.checking
                onClicked: Daemon.command("traducteur", "key", [key.text.trim()])
            }
        }

        Text {
            width: parent.width
            visible: text !== ""
            text: root.payload?.key_problem ?? ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: Theme.danger
            font.pixelSize: Theme.textBody
            font.family: Theme.fontFamily
        }

        Row {
            spacing: Theme.spaceSmall

            Button {
                icon: "open_in_new"
                text: "My keys on deepl.com"
                onClicked: Daemon.command("traducteur", "get-key", [])
            }

            Button {
                visible: root.deepl
                tone: "ghost"
                icon: "trash"
                text: "Forget this key"
                onClicked: Daemon.command("traducteur", "forget-key", [])
            }
        }

        Caption {
            width: parent.width
            text: "The key stays on this computer, in a file only you can read. The texts you translate go to DeepL, or to Anthropic with Claude Code."
            wrapMode: Text.Wrap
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
                const parts = [];
                if (root.page.text !== undefined) {
                    parts.push(`${root.page.from ? `${root.page.from} → ` : ""}${root.page.into} with ${root.page.engine}`);
                    if (root.page.note)
                        parts.push(root.page.note);
                } else if (root.payload?.engine) {
                    parts.push(`Translates with ${root.payload.engine}`);
                }
                if (root.deepl && root.usage && !root.page.note)
                    parts.push(`${root.usage.count.toLocaleString(Qt.locale(), "f", 0)} of ${root.usage.limit.toLocaleString(Qt.locale(), "f", 0)} characters used`);
                return parts.join(" · ");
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
