import QtQuick
import qs.island

// Every session, in the order they came: its project's folder, and what it
// does since when. The cross forgets one, Clear done the ones that finished.
Item {
    id: root

    property var payload: ({})
    readonly property var sessions: payload.sessions ?? []
    // Moves on so the times stay right while the list is open.
    property real now: Date.now()

    // "Working for 5 min", "Needs you", "Done 2 h ago".
    function doing(session: var): string {
        const minutes = Math.floor(Math.max(0, now - session.since) / 60000);
        const time = minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
        switch (session.state) {
        case "waiting":
            return minutes < 1 ? "Needs you" : `Needs you for ${time}`;
        case "done":
            return minutes < 1 ? "Done just now" : `Done ${time} ago`;
        default:
            return minutes < 1 ? "Working" : `Working for ${time}`;
        }
    }

    // Changes the rows that changed, so the list stays where it's scrolled.
    function sync() {
        for (let i = rows.count - 1; i >= 0; i--) {
            if (!sessions.some(session => session.key === rows.get(i).key))
                rows.remove(i);
        }
        sessions.forEach((session, i) => {
            const row = {
                key: session.key,
                folder: session.folder,
                status: session.state,
                doing: doing(session)
            };
            if (i < rows.count)
                rows.set(i, row);
            else
                rows.append(row);
        });
    }

    implicitWidth: 400
    implicitHeight: column.implicitHeight + Theme.padding * 2
    onSessionsChanged: {
        now = Date.now();
        sync();
    }
    onNowChanged: sync()
    Component.onCompleted: sync()

    ListModel {
        id: rows
    }

    Timer {
        interval: 10000
        running: root.visible
        repeat: true
        onTriggered: root.now = Date.now()
    }

    Column {
        id: column

        anchors.fill: parent
        anchors.margins: Theme.padding
        spacing: Theme.spaceSmall

        PanelHeader {
            width: parent.width
            title: "Coding agents"

            ActionButton {
                visible: root.sessions.some(session => session.state === "done")
                text: "Clear done"
                onClicked: Daemon.command("coding-agents", "clear", ["done"])
            }
        }

        ListView {
            id: list

            width: parent.width
            // Six rows, then it scrolls.
            height: Math.min(contentHeight, 6 * 56)
            clip: true
            // No marks turning below the edge.
            cacheBuffer: 0
            boundsBehavior: Flickable.StopAtBounds
            model: rows

            delegate: Item {
                id: entry

                required property int key
                required property string folder
                required property string status
                required property string doing

                width: ListView.view ? ListView.view.width : 0
                height: 56

                Glyph {
                    id: mark

                    anchors.left: parent.left
                    anchors.leftMargin: Theme.spaceSmall
                    anchors.verticalCenter: parent.verticalCenter
                    status: entry.status
                    size: 24
                }

                Column {
                    anchors.left: mark.right
                    anchors.leftMargin: Theme.spaceMedium
                    anchors.right: forget.left
                    anchors.rightMargin: Theme.spaceMedium
                    anchors.verticalCenter: parent.verticalCenter

                    Text {
                        width: parent.width
                        text: entry.folder || "Claude Code"
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        color: Theme.foreground
                        font.pixelSize: Theme.textBody
                        font.family: Theme.fontFamily
                        font.weight: Theme.weightTitle
                    }

                    Text {
                        width: parent.width
                        text: entry.doing
                        elide: Text.ElideRight
                        color: entry.status === "waiting" ? Theme.accent : Theme.muted
                        font.pixelSize: Theme.textCaption
                        font.family: Theme.fontFamily
                    }
                }

                IconButton {
                    id: forget

                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    icon: "close"
                    size: 15
                    onClicked: Daemon.command("coding-agents", "clear", [String(entry.key)])
                }
            }

            WheelScroll {
                view: list
            }

            ScrollFade {
                view: list
            }
        }
    }
}
