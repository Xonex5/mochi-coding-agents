import QtQuick
import qs.island

// The wide bubble, when the user asks for it: the marks, then what the one
// session does, like "my-project needs you", or how many do what.
Row {
    id: root

    property var payload: ({})
    readonly property var sessions: payload.sessions ?? []
    readonly property string tooltip: bubble.tooltip
    readonly property string summary: {
        if (sessions.length === 1)
            return `${bubble.name(sessions[0])} ${bubble.doing(sessions[0].state)}`;
        const count = status => sessions.filter(session => session.state === status).length;
        return [[count("waiting"), "waiting"], [count("working"), "working"], [count("done"), "done"]].filter(([n]) => n > 0).map(([n, what]) => `${n} ${what}`).join(" · ");
    }

    spacing: Theme.spaceTiny

    Bubble {
        id: bubble

        anchors.verticalCenter: parent.verticalCenter
        payload: root.payload
    }

    Text {
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, 200)
        text: root.summary
        elide: Text.ElideRight
        textFormat: Text.PlainText
        color: Theme.foreground
        font.pixelSize: Theme.textBody
        font.family: Theme.fontFamily
        font.weight: Theme.weightTitle
    }
}
