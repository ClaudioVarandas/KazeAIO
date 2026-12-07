// lianctl tray: profile switch, temperatures and fan speeds.
// Talks to lianctld through the `lianctl` CLI (status --json, profile, boost).
import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.components as PC3
import org.kde.plasma.plasma5support as P5Support
import org.kde.kirigami as Kirigami

PlasmoidItem {
    id: root

    readonly property int pollMs: 2000
    readonly property int histLen: 300 // 10 min of samples

    property var st: null
    property bool online: false
    property string offlineReason: ""
    property string lastError: ""
    property var hist: ({})
    property string pendingProfile: ""
    property bool appAvailable: false

    readonly property string profile: pendingProfile !== "" ? pendingProfile
                                     : (st && st.profile ? st.profile : "")
    readonly property color accent: profileColor(profile)
    readonly property var lostSensors: online ? st.sensors.filter(s => s.lost).map(s => sensorLabel(s.name)) : []
    readonly property bool boosting: online && st.boost_left_s !== null && st.boost_left_s !== undefined
    readonly property string phase: online ? (st.phase || "running") : ""
    readonly property var profiles: online ? orderProfiles(st.profiles || []) : []

    readonly property string stateText: !online ? "daemon parado"
        : lostSensors.length ? "sensor perdido"
        : phase !== "running" ? phase
        : boosting ? "boost " + mmss(st.boost_left_s)
        : "normal"
    readonly property color stateColor: (!online || lostSensors.length) ? Kirigami.Theme.negativeTextColor
        : (phase !== "running" || boosting) ? Kirigami.Theme.neutralTextColor
        : Kirigami.Theme.positiveTextColor

    // ── helpers ────────────────────────────────────────────────────────
    function profileColor(p) {
        if (p === "silent") return "#3d9bff";
        if (p === "performance") return "#ff2a3d";
        return "#a64dff";
    }
    function profileLabel(p) {
        const known = { silent: "Silent", balance: "Balance", performance: "Performance" };
        return known[p] || (p.charAt(0).toUpperCase() + p.slice(1));
    }
    function orderProfiles(list) {
        const order = ["silent", "balance", "performance"];
        const known = order.filter(p => list.indexOf(p) >= 0);
        return known.concat(list.filter(p => order.indexOf(p) < 0));
    }
    function sensorLabel(n) {
        return ({ coolant: "Líquido", cpu: "CPU", gpu: "GPU" })[n] || n;
    }
    function outputLabel(n) {
        return ({ radiator: "Radiador", front: "Frente", bottom: "Baixo", rear: "Trás", pump: "Bomba" })[n] || n;
    }
    function temp(c) {
        return (c === null || c === undefined) ? "--" : Math.round(c) + "°";
    }
    function rpm(list) {
        if (!list || list.length === 0) return "";
        let sum = 0;
        for (const r of list) sum += r;
        return Math.round(sum / list.length) + " rpm";
    }
    function mmss(s) {
        return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
    }
    function alpha(c, a) {
        return Qt.rgba(c.r, c.g, c.b, a);
    }

    // ── daemon I/O ─────────────────────────────────────────────────────
    function onStatus(data) {
        if (data["exit code"] !== 0) {
            online = false;
            offlineReason = (data.stderr || "").trim().replace(/^Error: /, "");
            return;
        }
        let s;
        try {
            s = JSON.parse(data.stdout);
        } catch (e) {
            online = false;
            offlineReason = "resposta inválida do lianctl";
            return;
        }
        st = s;
        online = true;
        offlineReason = "";
        if (pendingProfile !== "" && s.profile === pendingProfile) pendingProfile = "";
        const next = {};
        for (const sn of s.sensors) {
            const arr = (hist[sn.name] || []).slice(-(histLen - 1));
            arr.push(sn.celsius);
            next[sn.name] = arr;
        }
        hist = next;
    }

    function run(args) {
        runner.connectSource("lianctl " + args);
    }
    function setProfile(p) {
        if (p === profile) return;
        pendingProfile = p;
        run("profile " + p);
    }
    function cycleProfile() {
        if (profiles.length < 2) return;
        setProfile(profiles[(profiles.indexOf(profile) + 1) % profiles.length]);
    }

    P5Support.DataSource {
        id: poll
        engine: "executable"
        connectedSources: ["lianctl status --json"]
        interval: root.pollMs
        onNewData: (source, data) => root.onStatus(data)
    }

    P5Support.DataSource {
        id: runner
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source);
            if (source.startsWith("command -v")) {
                root.appAvailable = data["exit code"] === 0;
                return;
            }
            if (source.startsWith("setsid")) return;
            if (data["exit code"] !== 0) {
                root.lastError = (data.stderr || data.stdout || "falhou").trim().replace(/^Error: /, "");
                root.pendingProfile = "";
            } else {
                root.lastError = "";
            }
        }
    }

    Component.onCompleted: runner.connectSource("command -v lianctl-app")

    // ── panel / tray ───────────────────────────────────────────────────
    Plasmoid.status: (online && lostSensors.length === 0) ? PlasmaCore.Types.ActiveStatus
                                                          : PlasmaCore.Types.NeedsAttentionStatus
    toolTipMainText: online ? "lianctl · " + profileLabel(profile) : "lianctl"
    toolTipSubText: {
        if (!online) return "daemon parado";
        const t = st.sensors.map(s => sensorLabel(s.name) + " " + temp(s.celsius)).join(" · ");
        const o = st.outputs.filter(x => x.name === "radiator" || x.name === "pump")
                            .map(x => outputLabel(x.name) + " " + Math.round(x.percent || 0) + "%").join(" · ");
        return t + (o ? "\n" + o : "") + (boosting ? "\nboost " + mmss(st.boost_left_s) : "");
    }

    compactRepresentation: MouseArea {
        hoverEnabled: true
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton
        onClicked: mouse => {
            if (mouse.button === Qt.MiddleButton) root.cycleProfile();
            else root.expanded = !root.expanded;
        }
        FanGlyph {
            anchors.centerIn: parent
            width: Math.min(parent.width, parent.height) * 0.9
            height: width
            color: root.online ? root.accent : Kirigami.Theme.disabledTextColor
        }
    }

    fullRepresentation: ColumnLayout {
        Layout.minimumWidth: Kirigami.Units.gridUnit * 19
        Layout.preferredWidth: Kirigami.Units.gridUnit * 20
        Layout.minimumHeight: implicitHeight
        Layout.maximumHeight: implicitHeight
        spacing: Kirigami.Units.largeSpacing

        // Header
        RowLayout {
            Layout.fillWidth: true
            FanGlyph {
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Layout.preferredWidth
                color: root.online ? root.accent : Kirigami.Theme.disabledTextColor
            }
            Kirigami.Heading {
                text: "lianctl"
                level: 4
                Layout.fillWidth: true
            }
            Rectangle {
                Layout.preferredWidth: Kirigami.Units.smallSpacing * 2
                Layout.preferredHeight: Layout.preferredWidth
                radius: width / 2
                color: root.stateColor
            }
            PC3.Label {
                text: root.stateText
                opacity: 0.8
            }
        }

        // Daemon down
        ColumnLayout {
            visible: !root.online
            Layout.fillWidth: true
            PC3.Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: root.offlineReason || "Sem resposta do lianctld."
            }
            PC3.Label {
                text: "systemctl status lianctld"
                font.family: "monospace"
                opacity: 0.7
            }
        }

        // Profiles
        Segmented {
            visible: root.online && root.profiles.length > 0
            Layout.fillWidth: true
            options: root.profiles
            current: root.profile
            onPicked: name => root.setProfile(name)
        }

        // Temperatures
        ColumnLayout {
            visible: root.online
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: root.online ? root.st.sensors : []
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    PC3.Label {
                        text: root.sensorLabel(modelData.name)
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 4.5
                    }
                    PC3.Label {
                        text: root.temp(modelData.celsius)
                        color: modelData.lost ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                        font.weight: Font.DemiBold
                        font.features: { "tnum": 1 }
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                    }
                    Sparkline {
                        Layout.fillWidth: true
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 1.2
                        values: root.hist[modelData.name] || []
                    }
                }
            }
        }

        Kirigami.Separator {
            visible: root.online
            Layout.fillWidth: true
        }

        // Fans and pump
        ColumnLayout {
            visible: root.online
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: root.online ? root.st.outputs : []
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    PC3.Label {
                        text: root.outputLabel(modelData.name)
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 4.5
                    }
                    PC3.Label {
                        text: Math.round(modelData.percent || 0) + "%"
                        font.weight: Font.DemiBold
                        font.features: { "tnum": 1 }
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                    }
                    PC3.Label {
                        text: root.rpm(modelData.rpm)
                        opacity: 0.65
                        font.features: { "tnum": 1 }
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 4
                    }
                    Bar {
                        Layout.fillWidth: true
                        value: modelData.percent || 0
                    }
                }
            }
        }

        PC3.Label {
            visible: root.lastError !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.negativeTextColor
            text: root.lastError
        }

        // Actions
        RowLayout {
            visible: root.online
            Layout.fillWidth: true
            PC3.ToolButton {
                icon.name: root.boosting ? "media-playback-stop" : "speedometer"
                text: root.boosting ? "Parar boost · " + root.mmss(root.st.boost_left_s) : "Boost 10 min"
                onClicked: root.run(root.boosting ? "boost off" : "boost 10m")
            }
            Item { Layout.fillWidth: true }
            PC3.ToolButton {
                visible: root.appAvailable
                icon.name: "window-new"
                text: "Abrir app"
                onClicked: {
                    runner.connectSource("setsid -f lianctl-app");
                    root.expanded = false;
                }
            }
        }
    }

    // ── components ─────────────────────────────────────────────────────
    component FanGlyph: Item {
        id: glyph
        property color color: Kirigami.Theme.textColor
        Item {
            width: 24
            height: 24
            scale: glyph.width / 24
            transformOrigin: Item.TopLeft
            Repeater {
                model: 4
                delegate: Shape {
                    required property int index
                    anchors.fill: parent
                    rotation: index * 90
                    preferredRendererType: Shape.CurveRenderer
                    ShapePath {
                        strokeWidth: -1
                        fillColor: glyph.color
                        PathSvg {
                            path: "M 12 9.6 C 10.4 7.5 10.6 4.1 13.2 2.8 C 15.5 1.7 18 3 17.7 5.3 C 17.4 7.5 15 9 13.2 10.1 Z"
                        }
                    }
                }
            }
            Shape {
                anchors.fill: parent
                preferredRendererType: Shape.CurveRenderer
                ShapePath {
                    strokeWidth: -1
                    fillColor: glyph.color
                    PathSvg {
                        path: "M 14.1 12 A 2.1 2.1 0 1 1 9.9 12 A 2.1 2.1 0 1 1 14.1 12 Z"
                    }
                }
            }
        }
    }

    component Segmented: Rectangle {
        id: seg
        property var options: []
        property string current: ""
        signal picked(string name)
        implicitHeight: Kirigami.Units.gridUnit * 1.9
        radius: 7
        color: root.alpha(Kirigami.Theme.textColor, 0.07)
        border.color: root.alpha(Kirigami.Theme.textColor, 0.14)
        RowLayout {
            anchors.fill: parent
            anchors.margins: 2
            spacing: 2
            Repeater {
                model: seg.options
                delegate: Rectangle {
                    required property string modelData
                    readonly property bool active: modelData === seg.current
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    radius: 5
                    color: active ? root.profileColor(modelData)
                         : hover.containsMouse ? root.alpha(Kirigami.Theme.textColor, 0.08)
                         : "transparent"
                    Behavior on color { ColorAnimation { duration: 150 } }
                    PC3.Label {
                        anchors.centerIn: parent
                        text: root.profileLabel(modelData)
                        color: parent.active ? "white" : Kirigami.Theme.textColor
                        font.weight: parent.active ? Font.DemiBold : Font.Normal
                    }
                    MouseArea {
                        id: hover
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: seg.picked(parent.modelData)
                    }
                }
            }
        }
    }

    component Sparkline: Canvas {
        id: spark
        property var values: []
        property color lineColor: root.accent
        onValuesChanged: requestPaint()
        onLineColorChanged: requestPaint()
        onWidthChanged: requestPaint()
        onPaint: {
            const ctx = getContext("2d");
            ctx.reset();
            const v = (values || []).filter(x => x !== null && x !== undefined);
            if (v.length < 2) return;
            let lo = Math.min(...v), hi = Math.max(...v);
            if (hi - lo < 4) {
                const mid = (hi + lo) / 2;
                lo = mid - 2;
                hi = mid + 2;
            }
            const step = width / (root.histLen - 1);
            const x0 = width - (v.length - 1) * step;
            const y = t => height - 2 - (t - lo) / (hi - lo) * (height - 4);
            ctx.beginPath();
            ctx.moveTo(x0, y(v[0]));
            for (let i = 1; i < v.length; i++) ctx.lineTo(x0 + i * step, y(v[i]));
            ctx.lineWidth = 1.5;
            ctx.lineJoin = "round";
            ctx.strokeStyle = spark.lineColor;
            ctx.stroke();
            ctx.lineTo(width, height);
            ctx.lineTo(x0, height);
            ctx.closePath();
            ctx.fillStyle = root.alpha(spark.lineColor, 0.15);
            ctx.fill();
        }
    }

    component Bar: Rectangle {
        property real value: 0
        implicitHeight: 6
        radius: 3
        color: root.alpha(Kirigami.Theme.textColor, 0.12)
        Rectangle {
            width: parent.width * Math.max(0, Math.min(100, parent.value)) / 100
            height: parent.height
            radius: 3
            color: root.accent
            Behavior on width { NumberAnimation { duration: 400; easing.type: Easing.OutCubic } }
        }
    }
}
