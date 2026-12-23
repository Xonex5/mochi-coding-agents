import QtQuick
import qs.island

// A session that started waiting for you, like "my-project needs you", or
// one that finished. A click opens the list.
Item {
    id: root

    property var payload: ({})

    implicitWidth: row.implicitWidth + Theme.padding * 2
    implicitHeight: 40

    Row {
        id: row

        anchors.centerIn: parent
        spacing: Theme.spaceSmall

        Glyph {
            anchors.verticalCenter: parent.verticalCenter
            status: root.payload.state ?? "done"
            size: 24
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, 240)
            text: root.payload.folder || "Claude Code"
            elide: Text.ElideRight
            textFormat: Text.PlainText
            color: Theme.foreground
            font.pixelSize: Theme.textBody
            font.family: Theme.fontFamily
            font.weight: Theme.weightTitle
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            text: root.payload.state === "waiting" ? "needs you" : "is done"
            color: Theme.muted
            font.pixelSize: Theme.textBody
            font.family: Theme.fontFamily
        }
    }
}
