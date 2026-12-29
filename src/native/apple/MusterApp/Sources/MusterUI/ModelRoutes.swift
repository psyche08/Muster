#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// Only drafts live here. Discovery, probes and preview always refer to
/// the revision loaded from the local host.
struct GatewayTarget: View {
    @Binding var item: Muster_V1_LlmGateway
    let devices: [Muster_V1_LlmDeviceOption]

    var body: some View {
        if item.hasDevice || !devices.isEmpty {
            Picker("Connection", selection: Binding(get: { item.hasDevice ? item.device.device : "" }, set: { id in
                if id.isEmpty { item.clearDevice(); return }
                guard let peer = devices.first(where: { $0.device == id }) else { return }
                item.baseURL = ""
                item.keyless = false
                item.device = .with { $0.network = peer.network; $0.device = id; $0.port = 8000 }
            })) {
                Text("API URL").tag("")
                ForEach(devices, id: \.device) { peer in
                    Text(verbatim: "\(peer.label) · \(peer.device.prefix(8))").tag(peer.device)
                }
                if item.hasDevice && !devices.contains(where: { $0.device == item.device.device }) {
                    Text("Device unavailable").tag(item.device.device)
                }
            }
        }
        if item.hasDevice {
            TextField("VNet port", value: $item.device.port, format: .number.grouping(.never))
            TextField("API prefix", text: $item.device.prefix)
        } else {
            TextField("API URL", text: $item.baseURL)
            Toggle("No key (numeric loopback only)", isOn: $item.keyless)
        }
        if !item.keyless { Toggle("Use x-api-key for routes", isOn: $item.apiKeyHeader) }
        if item.hasDevice || item.keyless || item.apiKeyHeader {
            Text("Use this provider in a route group.").font(.caption).foregroundStyle(.secondary)
        }
    }
}

struct ModelRoutes: View {
    let core: MusterCore
    let view: Muster_App_GatewayView
    @Binding var draft: Muster_V1_LlmConfig
    let hasKeys: Bool
    @State private var expanded = Set<String>()
    @State private var testing: String?

    var body: some View {
        Section {
            ForEach(draft.routes, id: \.id) { item in
                let id = item.id
                DisclosureGroup(isExpanded: Binding(get: { expanded.contains(id) }, set: { open in
                    if open { expanded.insert(id) } else { expanded.remove(id) }
                })) {
                    RouteFields(route: Binding(get: { draft.routes.first { $0.id == id } ?? item }, set: { next in
                        guard let index = draft.routes.firstIndex(where: { $0.id == id }) else { return }
                        draft.routes[index] = next
                    }), providers: draft.gateways, inspection: view.inspection)
                    HStack {
                        Button("Test saved route") { testing = id }
                            .disabled(view.busy || draft != view.config || hasKeys)
                        Spacer()
                        Button("Remove route", role: .destructive) {
                            draft.routes.removeAll { $0.id == id }
                        }.disabled(GatewaySettings.inUse(id, in: draft))
                    }.buttonStyle(.borderless)
                } label: {
                    Text(verbatim: item.name.isEmpty ? String(localized: "New route") : item.name)
                }
            }
            Button {
                let id = UUID().uuidString
                draft.routes.append(.with { $0.id = id; $0.firstContentSeconds = 120 })
                expanded.insert(id)
            } label: { Label("Add route", systemImage: "plus") }.buttonStyle(.borderless)
            if view.inspection.tested { Label("Route test passed", systemImage: "checkmark.circle") }
            DisclosureGroup("Saved routes and recent attempts") {
                LabeledContent("Managed CLI sessions", value: String(view.inspection.managedSessions))
                LabeledContent("Retired sessions / pins / endpoints / routes",
                               value: "\(view.inspection.retiredSessions) / \(view.inspection.retiredPins) / \(view.inspection.retiredEndpoints) / \(view.inspection.retiredRoutes)")
                if !view.inspection.usage.isEmpty {
                    Text("UTC · Requests / attempts · Input / output · Missing usage").font(.caption)
                    ForEach(view.inspection.usage, id: \.date) { day in
                        Text(verbatim: "\(day.date) · \(day.requests) / \(day.attempts) · ↑\(day.input) ↓\(day.output) · \(day.unreported)").font(.caption).monospacedDigit()
                    }
                }
                ForEach(Array(view.inspection.preview.enumerated()), id: \.offset) { entry in
                    Text(verbatim: entry.element).font(.caption)
                }
                ForEach(Array(view.inspection.attempts.prefix(50).enumerated()), id: \.offset) { entry in
                    let a = entry.element
                    VStack(alignment: .leading) {
                        Text(verbatim: "#\(String(a.requestID, radix: 16).suffix(6)) · \(a.route) · \(a.provider) · \(a.model) · \(a.protocol)")
                        Text(verbatim: "\(a.result) · \(a.firstContentMs) / \(a.elapsedMs) ms · ↑\(a.hasInput ? String(a.input) : "–") ↓\(a.hasOutput ? String(a.output) : "–")")
                            .foregroundStyle(.secondary)
                    }.font(.caption).textSelection(.enabled)
                }
                HStack {
                    Button("Refresh diagnostics") { core.send(.gatewaySettings(.init())) }
                    Button("Clear diagnostics", role: .destructive) {
                        core.send(.gatewaySettings(.with { $0.clearDiagnostics_p = true }))
                    }
                }.buttonStyle(.borderless)
                    .disabled(view.busy || draft != view.config || hasKeys)
            }
        } header: {
            Text("Model routes")
        } footer: {
            Text("Members are tried in order. Translation uses Chat. AX requires tools and Chat or Messages. Save before testing.")
        }
        .confirmationDialog("Send a fixed test prompt? Charges may apply.", isPresented: Binding(
            get: { testing != nil }, set: { if !$0 { testing = nil } }
        )) {
            Button("Test saved route") {
                guard let id = testing else { return }
                core.send(.gatewaySettings(.with { $0.testRoute = id }))
            }
        }
    }
}

private struct RouteFields: View {
    @Binding var route: Muster_V1_LlmRoute
    let providers: [Muster_V1_LlmGateway]
    let inspection: Muster_V1_LlmInspection

    var body: some View {
        TextField("Route name", text: $route.name)
        Toggle("Allow external HTTPS providers", isOn: $route.allowExternal)
        Toggle("Codex CLI", isOn: $route.codex)
        Toggle("Claude CLI", isOn: $route.claude)
        Toggle("Paired CLI controllers", isOn: $route.remoteCli)
        Toggle("Multica tasks", isOn: $route.multica)
        Toggle("Pause new bindings", isOn: $route.paused)
        Text("Removing a route or member can stop sessions and tasks that use it. Pause new bindings to let existing work continue.").font(.footnote).foregroundStyle(.secondary)
        TextField("First content timeout (seconds)", value: $route.firstContentSeconds, format: .number)
        ForEach(Array(route.members.indices), id: \.self) { i in
            member(i)
        }
        Button("Add member") {
            route.members.append(.with { $0.gateway = providers.first?.id ?? ""; $0.protocol = "chat" })
        }.disabled(providers.isEmpty).buttonStyle(.borderless)
    }

    @ViewBuilder private func member(_ i: Int) -> some View {
        let binding = Binding<Muster_V1_LlmMember>(get: {
            route.members.indices.contains(i) ? route.members[i] : .init()
        }, set: { value in
            if route.members.indices.contains(i) { route.members[i] = value }
        })
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(verbatim: "#\(i + 1)").monospacedDigit()
                Picker("Gateway", selection: binding.gateway) {
                    ForEach(providers, id: \.id) { p in Text(verbatim: p.name).tag(p.id) }
                }
                Button { route.members.swapAt(i, i - 1) } label: { Image(systemName: "arrow.up") }.disabled(i == 0)
                Button { route.members.swapAt(i, i + 1) } label: { Image(systemName: "arrow.down") }.disabled(i + 1 >= route.members.count)
                Button(role: .destructive) { route.members.remove(at: i) } label: { Image(systemName: "minus.circle") }
            }.buttonStyle(.borderless)
            HStack {
                TextField("Model", text: binding.model)
                if inspection.provider == binding.wrappedValue.gateway && !inspection.models.isEmpty {
                    Menu("Models") {
                        ForEach(inspection.models, id: \.self) { id in
                            Button { binding.wrappedValue.model = id } label: { Text(verbatim: id) }
                        }
                    }
                }
            }
            Picker("Protocol", selection: binding.protocol) {
                ForEach(["chat", "messages", "responses"], id: \.self) { p in
                    Text(verbatim: p.capitalized).tag(p)
                }
            }
            HStack {
                Toggle("Tool calls", isOn: binding.tools)
                Toggle("Image input", isOn: binding.images)
                Toggle("Reasoning content", isOn: binding.reasoningContent)
            }.toggleStyle(.switch).controlSize(.small)
        }.padding(.vertical, 5)
    }
}
#endif
