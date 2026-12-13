import UIKit

final class WorkPage: ListPage {
    init(_ api: API) {
        super.init("Work", empty: "请先在电脑上打开协作空间")
        source = { [weak self] in
            let spaces = try await api.json(.workspaceList).rows("workspaces")
            return [Section("协作空间", spaces.map { space in
                let role = ["owner": "所有者", "admin": "管理员", "editor": "编辑者", "viewer": "只读"]
                return Item(space.text("name"), role[space.text("role")] ?? "", symbol: "rectangle.3.group") { [weak self] in
                    self?.push(WorkspacePage(api, space))
                }
            })]
        }
    }
    required init?(coder: NSCoder) { nil }
}

private final class WorkspacePage: ListPage {
    let api: API
    let workspace: Record
    var spaces: [Record] = []
    var edit = false

    init(_ api: API, _ workspace: Record) {
        self.api = api
        self.workspace = workspace
        super.init(workspace.text("name", "协作空间"))
        source = { [weak self] in
            guard let self else { return [] }
            let overview = try await call(.workspaceOverview)
            spaces = overview.rows("spaces")
            edit = !overview.flag("offlineReadOnly") && overview.object("workspace").text("role", workspace.text("role")) != "viewer"
            return [Section("", [
                Item("待办", symbol: "checklist") { [weak self] in self?.todos() },
                Item("文档", symbol: "doc.text") { [weak self] in self?.documents() },
                Item("知识库", symbol: "books.vertical") { [weak self] in self?.knowledge() },
                Item("调研结果", symbol: "chart.bar") { [weak self] in self?.surveys() }
            ], footer: edit ? nil : "此空间当前为只读。")]
        }
    }
    required init?(coder: NSCoder) { nil }

    @discardableResult
    func call(_ op: Endpoint, _ fields: Record = [:]) async throws -> Record {
        var input = fields
        input["workspaceId"] = workspace.text("workspaceId")
        return try await api.json(op, input)
    }

    private func newInSpace(_ title: String, from page: ListPage, submit: @escaping (String, String) -> Void) {
        guard !spaces.isEmpty else { page.showError(ServiceError("请先在电脑上创建分区")); return }
        func name(_ id: String) {
            page.ask(title, placeholder: "标题", button: "新建") { submit(id, $0) }
        }
        if spaces.count == 1 { name(spaces[0].text("id")); return }
        page.choose("选择分区", rows: spaces.map { Item($0.text("name"), id: $0.text("id")) }) { ids in
            if let id = ids.first { name(id) }
        }
    }

    private func todos() {
        let page = ListPage("待办", empty: "暂无待办")
        if edit {
            page.navigationItem.rightBarButtonItem = buttonItem("plus", "新建待办") { [weak page, self] in
                guard let page else { return }
                newInSpace("新建待办", from: page) { spaceId, title in
                    page.performTask {
                        _ = try await self.api.json(.workspaceTodosUpsert, WorkspaceTodoChange(workspaceId: self.workspace.text("workspaceId"), spaceId: spaceId, title: title).fields())
                        TouchFeedback.play(.success, from: page)
                        page.reload()
                    }
                }
            }
        }
        page.source = { [weak page, self] in
            let all = try await call(.workspaceTodosList).rows("todos")
            return [("todo", "待处理"), ("doing", "进行中"), ("done", "已完成")].map { state, label in
                Section(label, all.filter { $0.text("status") == state }.map { task in
                    Item(task.text("title"), task.text("bodyMd", task.text("assigneeName")),
                         symbol: state == "done" ? "checkmark.circle.fill" : "circle") { [weak page, self] in
                        guard let page else { return }
                        editTodo(task, from: page)
                    }
                })
            }
        }
        push(page)
    }

    private func editTodo(_ task: Record, from page: ListPage) {
        let title = task.text("title")
        if !edit { page.push(TextPage(title, text: task.text("bodyMd"))); return }
        let form = UIAlertController(title: title, message: task.text("bodyMd").nilIfEmpty, preferredStyle: .alert)
        func update(_ patch: Record) async throws {
            var input = patch
            input["id"] = task["id"]
            input["expectedRevision"] = task["revision"]
            try await call(.workspaceTodosUpsert, input)
            page.reload()
        }
        let done = task.text("status") == "done"
        form.addAction(dialogAction(title: done ? "重新打开" : "标为完成", style: .default) { _ in
            page.performTask {
                try await update(["status": done ? "todo" : "done"])
                TouchFeedback.play(.success, from: page)
            }
        })
        form.addAction(dialogAction(title: "编辑", style: .default) { _ in
            let edit = TextPage("编辑待办", text: title + "\n" + task.text("bodyMd")) { text in
                let parts = text.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: false)
                guard let name = parts.first.map(String.init)?.trimmed.nilIfEmpty else { throw ServiceError("标题不能为空") }
                try await update(["title": name, "bodyMd": parts.count > 1 ? String(parts[1]) : ""])
            }
            edit.navigationItem.prompt = "第一行是标题，以下为说明"
            page.sheet(edit)
        })
        form.addAction(dialogAction(title: "取消", style: .cancel))
        page.present(form, animated: true)
    }

    private func documents() {
        let page = ListPage("文档", empty: "暂无文档")
        if edit {
            page.navigationItem.rightBarButtonItem = buttonItem("plus", "新建文档") { [weak page, self] in
                guard let page else { return }
                newInSpace("新建文档", from: page) { space, title in
                    page.performTask {
                        let doc = try await self.call(.workspaceDocsCreate, ["spaceId": space, "title": title]).object("doc")
                        TouchFeedback.play(.success, from: page)
                        page.reload()
                        self.document(doc, from: page, proposal: false)
                    }
                }
            }
        }
        page.source = { [weak page, self] in
            let docs = try await call(.workspaceDocsList, ["docType": "doc"]).rows("docs")
            return spaces.map { space in
                Section(space.text("name"), docs.filter { $0.text("spaceId") == space.text("id") }.map { doc in
                    Item(doc.text("title"), String(doc.text("contentMd").prefix(130)), symbol: "doc.text") { [weak page, self] in
                        if let page { document(doc, from: page, proposal: false) }
                    }
                })
            }
        }
        push(page)
    }

    private func document(_ item: Record, from list: ListPage, proposal: Bool) {
        list.performTask { [self] in
            let id = item.text("id")
            let info = try await call(.workspaceDocsGet, ["docId": id]).object("doc")
            let text = info.text("contentMd")
            let title = info.text("title")
            let page = TextPage(title, text: text)
            let supported = info["contentJson"] == nil || !text.isEmpty
            if edit && supported {
                page.navigationItem.rightBarButtonItem = buttonItem(proposal ? "text.bubble" : "pencil", proposal ? "提交建议" : "编辑") { [weak page, self] in
                    guard let page else { return }
                    page.performTask { [page] in
                        let lease: Record
                        if proposal {
                            lease = [:]
                        } else {
                            let result = try await self.call(.workspaceDocsLock, ["docId": id])
                            let acquiredAt = result.object("lock").number("acquiredAt")
                            guard acquiredAt > 0 else { throw ServiceError("没有取得文档编辑锁，请重新打开文档") }
                            lease = ["docId": id, "acquiredAt": acquiredAt]
                        }
                        let latest: Record
                        do { latest = try await self.call(.workspaceDocsGet, ["docId": id]).object("doc") }
                        catch {
                            if !proposal { _ = try? await self.call(.workspaceDocsUnlock, lease) }
                            throw error
                        }
                        let editor = TextPage(proposal ? "建议修改" : title, text: latest.text("contentMd")) { [weak page] value in
                            if proposal {
                                var input: Record = ["targetDocId": id, "spaceId": latest.text("spaceId"),
                                                     "proposedTitle": latest.text("title"), "baseRevision": latest.number("revision"),
                                                     "proposedMd": value]
                                input["meta"] = latest["meta"]
                                try await self.call(.workspaceKbPropose, input)
                                page?.navigationItem.prompt = "建议已提交，等待审核"
                            } else {
                                _ = try await self.call(.workspaceDocsLock, lease)
                                let changes = WorkspaceDocumentSave(workspaceId: self.workspace.text("workspaceId"), docId: id,
                                                                    expectedRevision: latest.number("revision"), contentMd: value)
                                _ = try await self.api.json(.workspaceDocsSave, changes.fields())
                                page?.editor.text = value
                                list.reload()
                            }
                        }
                        if !proposal {
                            editor.close = { [self] in Task { _ = try? await self.call(.workspaceDocsUnlock, lease) } }
                            editor.latest = { try await self.call(.workspaceDocsGet, ["docId": id]).object("doc").text("contentMd") }
                        }
                        page.sheet(editor)
                    }
                }
            } else if !supported { page.navigationItem.prompt = "此文档包含仅可在电脑显示的内容" }
            list.push(page)
        }
    }

    private func knowledge() {
        let page = ListPage("知识库", empty: "没有匹配的词条")
        var query = ""
        page.navigationItem.rightBarButtonItem = buttonItem("magnifyingglass", "检索知识库") { [weak page] in
            guard let page else { return }
            let alert = UIAlertController(title: "检索知识库", message: nil, preferredStyle: .alert)
            alert.addTextField { $0.text = query }
            alert.addAction(dialogAction(title: "查询", style: .default) { [weak alert] _ in
                query = alert?.textFields?.first?.text?.trimmed ?? ""
                page.reload()
            })
            alert.addAction(dialogAction(title: "取消", style: .cancel))
            page.present(alert, animated: true)
        }
        page.source = { [weak page, self] in
            let docs = try await call(.workspaceKbSearch, query.isEmpty ? [:] : ["q": query]).rows("runbooks")
            return [Section(query, docs.map { doc in
                Item(doc.text("title"), String(doc.text("contentMd").prefix(150)), symbol: "book.closed") { [weak page, self] in
                    if let page { document(doc, from: page, proposal: true) }
                }
            })]
        }
        push(page)
    }

    private func surveys() {
        let page = ListPage("调研结果", empty: "暂无调研")
        page.source = { [weak page, self] in
            let surveys = try await call(.workspaceSurveysList).rows("surveys")
            return [Section("", surveys.map { survey in
                Item(survey.text("title"), survey.text("introMd"), symbol: "chart.bar") { [weak page, self] in
                    let detail = ListPage(survey.text("title"))
                    detail.source = { [weak detail] in
                        let request = ["surveyId": survey.text("id")]
                        let summary = try await self.call(.workspaceSurveysSummary, request).object("summary")
                        let fields = summary.object("survey").rows("fields")
                        var result = [Section("答卷", [Item("有效 \(summary.number("validResponses")) 份，共 \(summary.number("totalResponses")) 份")])]
                        do {
                            let records = try await self.call(.workspaceSurveysResponses, request).rows("responses")
                            result.append(Section("最近答卷", records.enumerated().map { offset, record in
                                let values = record.object("answers")
                                let lines = values.keys.sorted().map { key -> String in
                                    let name = fields.first { $0.text("id") == key }?.text("label", key) ?? key
                                    return name + "\n" + String(describing: values[key] ?? "")
                                }.joined(separator: "\n\n")
                                return Item("答卷 \(offset + 1)", record.flag("flaggedInvalid") ? "无效" : "") { [weak detail] in
                                    detail?.push(TextPage("答卷", text: lines))
                                }
                            }))
                        } catch let error as ServiceError where error.status == 403 {
                            result.append(Section("", [Item("当前角色只能查看汇总")]))
                        }
                        return result
                    }
                    page?.push(detail)
                }
            })]
        }
        push(page)
    }
}
