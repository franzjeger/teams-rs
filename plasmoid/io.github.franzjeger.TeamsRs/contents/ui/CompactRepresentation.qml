/*
    SPDX-FileCopyrightText: 2027 Frank Andreas Lia
    SPDX-License-Identifier: MIT
*/

pragma ComponentBehavior: Bound

import QtQuick
import org.kde.kirigami as Kirigami

FocusScope {
    id: compact
    required property var plasmoidItem

    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: "Microsoft Teams"
    Accessible.description: plasmoidItem.statusHeadline
    Accessible.onPressAction: toggle()

    function toggle() {
        plasmoidItem.expanded = !plasmoidItem.expanded;
    }

    Keys.onSpacePressed: toggle()
    Keys.onReturnPressed: toggle()
    Keys.onEnterPressed: toggle()

    MouseArea {
        id: mouse
        anchors.fill: parent
        hoverEnabled: true
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton
        onClicked: event => {
            if (event.button === Qt.MiddleButton) {
                compact.plasmoidItem.toggleMute();
            } else {
                compact.toggle();
            }
        }
    }

    Kirigami.Icon {
        id: icon
        anchors.fill: parent
        source: "teams-rs"
        opacity: compact.plasmoidItem.running ? 1.0 : 0.65
        active: mouse.containsMouse || compact.activeFocus
    }

    // Live meeting indicator dot (green = mic live, red = muted)
    Rectangle {
        visible: compact.plasmoidItem.running && compact.plasmoidItem.inMeeting
        width: Math.max(8, Math.round(parent.width * 0.36))
        height: width
        radius: width / 2
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        color: compact.plasmoidItem.muted ? "#ef4444" : "#22c55e"
        border.color: Kirigami.Theme.backgroundColor
        border.width: 1.5
    }

    // Crisp numeric unread badge (when not in a meeting)
    Rectangle {
        visible: compact.plasmoidItem.running
            && !compact.plasmoidItem.inMeeting
            && compact.plasmoidItem.unreadCount > 0
        height: Math.max(12, Math.round(parent.height * 0.48))
        width: Math.max(height, badgeText.implicitWidth + 6)
        radius: height / 2
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        color: "#ea580c"
        border.color: Kirigami.Theme.backgroundColor
        border.width: 1

        Text {
            id: badgeText
            anchors.centerIn: parent
            text: compact.plasmoidItem.unreadCount > 9 ? "9+" : String(compact.plasmoidItem.unreadCount)
            color: "#ffffff"
            font.pixelSize: Math.max(8, Math.round(parent.height * 0.68))
            font.bold: true
        }
    }
}
