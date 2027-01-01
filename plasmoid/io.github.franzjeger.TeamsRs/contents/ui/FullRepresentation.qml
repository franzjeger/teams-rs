/*
    SPDX-FileCopyrightText: 2027 Frank Andreas Lia
    SPDX-License-Identifier: MIT
*/

pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.plasma.components as PlasmaComponents3

ColumnLayout {
    id: full
    required property var host
    spacing: 0

    Layout.minimumWidth: Kirigami.Units.gridUnit * 19
    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
    Layout.minimumHeight: Kirigami.Units.gridUnit * 14
    Layout.preferredHeight: contentCol.implicitHeight + headerRow.implicitHeight + Kirigami.Units.largeSpacing * 4

    // Header
    RowLayout {
        id: headerRow
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Icon {
            source: "teams-rs"
            Layout.preferredWidth: Kirigami.Units.iconSizes.medium
            Layout.preferredHeight: Kirigami.Units.iconSizes.medium
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2

            Kirigami.Heading {
                text: "Microsoft Teams"
                level: 3
                Layout.fillWidth: true
            }

            PlasmaComponents3.Label {
                text: full.host.statusHeadline
                font.pointSize: Kirigami.Theme.smallFont.pointSize
                opacity: 0.8
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
        }

        Rectangle {
            visible: full.host.running && full.host.unreadCount > 0
            radius: height / 2
            color: "#ea580c"
            implicitWidth: Math.max(22, unreadPill.implicitWidth + 12)
            implicitHeight: 22

            Text {
                id: unreadPill
                anchors.centerIn: parent
                text: String(full.host.unreadCount)
                color: "#ffffff"
                font.bold: true
                font.pixelSize: 11
            }
        }
    }

    Kirigami.Separator { Layout.fillWidth: true }

    ColumnLayout {
        id: contentCol
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        // Primary action button
        PlasmaComponents3.Button {
            Layout.fillWidth: true
            highlighted: true
            icon.name: full.host.running ? (full.host.minimized ? "window-restore" : "window-minimize") : "media-playback-start"
            text: full.host.running
                ? (full.host.minimized ? "Show Microsoft Teams" : "Hide Microsoft Teams")
                : "Launch Microsoft Teams"
            onClicked: {
                full.host.toggleWindow();
                full.host.expanded = false;
            }
        }

        // Meeting / call controls
        ColumnLayout {
            visible: full.host.running
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            PlasmaComponents3.Label {
                text: "Call Controls"
                font.bold: true
                opacity: 0.75
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                PlasmaComponents3.Button {
                    Layout.fillWidth: true
                    icon.name: full.host.muted ? "microphone-sensitivity-muted" : "audio-input-microphone"
                    text: full.host.inMeeting && full.host.muted ? "Unmute" : "Mute"
                    onClicked: full.host.toggleMute()
                }

                PlasmaComponents3.Button {
                    Layout.fillWidth: true
                    icon.name: "camera-web"
                    text: "Camera"
                    onClicked: full.host.toggleCamera()
                }
            }

            PlasmaComponents3.Button {
                visible: full.host.inMeeting
                Layout.fillWidth: true
                icon.name: "call-stop"
                text: "Leave Call"
                onClicked: full.host.leaveCall()
            }
        }

        // Hardware PipeWire / Apple Silicon Camera Pipeline controls
        ColumnLayout {
            visible: full.host.running && full.host.cameraAvailable
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Separator { Layout.fillWidth: true }

            PlasmaComponents3.Label {
                text: "Camera Effects (PipeWire / ANE)"
                font.bold: true
                opacity: 0.75
            }

            RowLayout {
                visible: full.host.cameraFramingSupported
                Layout.fillWidth: true

                PlasmaComponents3.Label {
                    text: "Center Stage (Follow Face)"
                    Layout.fillWidth: true
                }

                PlasmaComponents3.Switch {
                    checked: full.host.cameraFraming
                    onToggled: full.host.setCameraFraming(checked)
                }
            }

            RowLayout {
                Layout.fillWidth: true

                PlasmaComponents3.Label {
                    text: "Background Blur"
                    Layout.fillWidth: true
                }

                PlasmaComponents3.Switch {
                    checked: full.host.cameraBackground === "blur"
                    onToggled: full.host.setCameraBackground(checked)
                }
            }
        }

        // Error feedback banner
        Kirigami.InlineMessage {
            visible: full.host.lastError.length > 0
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            text: full.host.lastError
        }

        Kirigami.Separator {
            visible: full.host.running
            Layout.fillWidth: true
        }

        // Footer actions
        RowLayout {
            visible: full.host.running
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            PlasmaComponents3.Button {
                Layout.fillWidth: true
                icon.name: "view-refresh"
                text: "Reload"
                onClicked: full.host.reloadTeams()
            }

            PlasmaComponents3.Button {
                Layout.fillWidth: true
                icon.name: "application-exit"
                text: "Quit"
                onClicked: {
                    full.host.quitTeams();
                    full.host.expanded = false;
                }
            }
        }
    }
}
