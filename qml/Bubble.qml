pragma ComponentBehavior: Bound

import QtQuick
import qs.island

// Every session, a mark each in the order they came, so one keeps its
// place: working, waiting for you, or done. Past four, the rest are counted.
// A click opens the list.
Item {
    id: root

    property var payload: ({})
    readonly property var sessions: payload.sessions ?? []
    // How many marks fit.
    readonly property int most: 4
    readonly property int marks: Math.min(sessions.length, most)
    // What the pointer resting on it shows beside it.
    readonly property string tooltip: sessions.map(session => `${root.name(session)} ${root.doing(session.state)}`).join("\n")

    function name(session: var): string {
        return session.folder || "Claude Code";
    }

    function doing(status: string): string {
        return status === "waiting" ? "needs you" : status === "done" ? "is done" : "is working";
    }

    implicitWidth: Math.max(26, row.implicitWidth + Theme.spaceSmall)
    implicitHeight: 26

    Row {
        id: row

        anchors.centerIn: parent
        spacing: 2

        // By number, so a change doesn't make every mark again.
        Repeater {
            model: root.marks

            Glyph {
                required property int index

                anchors.verticalCenter: parent ? parent.verticalCenter : undefined
                status: root.sessions[index]?.state ?? "done"
            }
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            visible: root.sessions.length > root.most
            text: `+${root.sessions.length - root.most}`
            color: Theme.muted
            font.pixelSize: Theme.textCaption
            font.family: Theme.fontFamily
            font.weight: Theme.weightTitle
        }
    }
}
