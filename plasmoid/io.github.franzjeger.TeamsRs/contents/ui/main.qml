/*
    SPDX-FileCopyrightText: 2027 Frank Andreas Lia
    SPDX-License-Identifier: MIT
*/

pragma ComponentBehavior: Bound

import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasmoid
import org.kde.plasma.workspace.dbus as DBus

PlasmoidItem {
    id: root

    readonly property string busName: "io.github.franzjeger.TeamsRs"
    readonly property string objectPath: "/io/github/franzjeger/TeamsRs"

    property bool running: false
    property bool connected: false
    property int unreadCount: 0
    property bool inMeeting: false
    property bool muted: false
    property bool minimized: false
    property bool cameraAvailable: false
    property bool cameraFramingSupported: false
    property bool cameraFraming: false
    property string cameraBackground: "off"
    property string lastError: ""

    readonly property string statusHeadline: {
        if (!running) return "Microsoft Teams is not running";
        if (!connected) return "Connecting to Microsoft Teams…";
        if (inMeeting) return muted ? "In meeting · Microphone muted" : "In meeting · Microphone live";
        if (unreadCount > 0) return unreadCount + (unreadCount === 1 ? " unread message" : " unread messages");
        return "Connected and ready";
    }

    readonly property bool needsAttention: running && (inMeeting || unreadCount > 0)

    switchWidth: Kirigami.Units.gridUnit * 12
    switchHeight: Kirigami.Units.gridUnit * 12

    Plasmoid.icon: "teams-rs"
    Plasmoid.status: needsAttention
        ? PlasmaCore.Types.NeedsAttentionStatus
        : PlasmaCore.Types.ActiveStatus
    toolTipMainText: "Microsoft Teams"
    toolTipSubText: statusHeadline

    function unwrapString(v) {
        let cur = v;
        for (let depth = 0; depth < 4 && cur !== null && typeof cur === "object" && !Array.isArray(cur); depth++) {
            if (cur.value !== undefined) {
                cur = cur.value;
            } else if (Array.isArray(cur.values) && cur.values.length > 0) {
                cur = cur.values[0];
            } else {
                break;
            }
        }
        return typeof cur === "string" ? cur : "";
    }

    function applySnapshot(text) {
        let data;
        try {
            data = JSON.parse(unwrapString(text) || "{}");
        } catch (_) {
            return;
        }
        connected = data.connected === true;
        unreadCount = Number(data.unread_count || 0);
        inMeeting = data.in_meeting === true;
        muted = data.muted === true;
        minimized = data.minimized === true;
        cameraAvailable = data.camera_available === true;
        cameraFramingSupported = data.camera_framing_supported === true;
        cameraFraming = data.camera_framing === true;
        cameraBackground = String(data.camera_background || "off");
        lastError = "";
    }

    function readState() {
        DBus.SessionBus.asyncCall({
            service: busName,
            path: objectPath,
            iface: busName,
            member: "GetState",
            arguments: []
        }, reply => {
            running = true;
            applySnapshot(reply);
        }, error => {
            lastError = error.error ? error.error.message : "";
        });
    }

    function callMethod(member, args) {
        lastError = "";
        DBus.SessionBus.asyncCall({
            service: busName,
            path: objectPath,
            iface: busName,
            member: member,
            arguments: args || []
        }, reply => {
            const text = root.unwrapString(reply);
            if (text.startsWith("{")) {
                applySnapshot(text);
            }
        }, error => {
            lastError = error.error ? error.error.message : "Action failed";
        });
    }

    function launchTeams() {
        lastError = "";
        DBus.SessionBus.asyncCall({
            service: "org.freedesktop.systemd1",
            path: "/org/freedesktop/systemd1",
            iface: "org.freedesktop.systemd1.Manager",
            member: "StartUnit",
            arguments: ["teams-rs.service", "replace"]
        }, () => {}, error => {
            lastError = error.error ? error.error.message : "Could not start teams-rs.service";
        });
    }

    function toggleWindow() {
        if (!running) {
            launchTeams();
            return;
        }
        callMethod("ToggleVisibility", []);
    }

    function raiseWindow() {
        if (!running) {
            launchTeams();
            return;
        }
        callMethod("Raise", []);
    }

    function toggleMute() {
        if (running) callMethod("ToggleMute", []);
    }

    function toggleCamera() {
        if (running) callMethod("ToggleCamera", []);
    }

    function leaveCall() {
        if (running) callMethod("LeaveCall", []);
    }

    function reloadTeams() {
        if (running) callMethod("Reload", []);
    }

    function quitTeams() {
        if (running) callMethod("Quit", []);
    }

    function setCameraFraming(enabled) {
        if (running) callMethod("SetCameraFraming", [enabled === true]);
    }

    function setCameraBackground(blurEnabled) {
        if (running) callMethod("SetCameraBackground", [blurEnabled ? "blur" : "off"]);
    }

    property DBus.DBusServiceWatcher serviceWatcher: DBus.DBusServiceWatcher {
        busType: DBus.BusType.Session
        watchedService: root.busName
        onRegisteredChanged: {
            if (registered) {
                root.running = true;
                root.readState();
            } else {
                root.running = false;
                root.connected = false;
                root.unreadCount = 0;
                root.inMeeting = false;
                root.muted = false;
                root.minimized = false;
            }
        }
    }

    property DBus.SignalWatcher stateSignals: DBus.SignalWatcher {
        busType: DBus.BusType.Session
        service: root.busName
        path: root.objectPath
        iface: root.busName

        function dbusStateChanged(stateJson) {
            root.running = true;
            root.applySnapshot(stateJson);
        }
    }

    compactRepresentation: CompactRepresentation {
        plasmoidItem: root
    }

    fullRepresentation: FullRepresentation {
        host: root
    }

    PlasmaCore.Action {
        id: openAction
        text: root.running ? "Show / Hide Microsoft Teams" : "Launch Microsoft Teams"
        icon.name: "teams-rs"
        onTriggered: root.toggleWindow()
    }

    PlasmaCore.Action {
        id: muteAction
        text: "Toggle Microphone Mute"
        icon.name: "microphone-sensitivity-muted"
        enabled: root.running
        onTriggered: root.toggleMute()
    }

    PlasmaCore.Action {
        id: quitAction
        text: "Quit Microsoft Teams"
        icon.name: "application-exit"
        enabled: root.running
        onTriggered: root.quitTeams()
    }

    Plasmoid.contextualActions: [openAction, muteAction, quitAction]

    Component.onCompleted: {
        if (serviceWatcher.registered) {
            running = true;
            readState();
        }
    }
}
