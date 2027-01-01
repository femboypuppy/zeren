-- Settings → Import: conversations Claude Code, Codex, Antigravity and opencode
-- recorded on this device, brought in as chats that carry on where they stopped.

local ds = require("@ds")
local search = require("@app/screens/settings/search")
local route = require("@app/screens/shell/route")

local M = {}

M.ID = "import"
M.TITLE = "Import"

search.index(M.ID, ui.t("settings.import.title"), ui.t("settings.import.terms"), {})

local AGENTS = {
	{ value = "claude-code", label = "Claude Code" },
	{ value = "codex", label = "Codex CLI" },
	{ value = "antigravity", label = "Antigravity" },
	{ value = "opencode", label = "opencode" },
}

local function note(words: any): Node
	return ui.text { words, color = "$text.secondary", text_size = "$font.size.md" }
end

local function fail(key: string, err: any)
	ds.toast.show { title = ui.t(key):get(), body = if type(err) == "string" then err else nil, tone = "danger" }
end

function M.view(): Node
	local agent = ui.use_state("claude-code")
	local folder = ui.use_state("")
	-- nil while the engine is reading
	local sources = ui.use_state(nil :: { any }?)
	local sessions = ui.use_state(nil :: { any }?)
	local busy = ui.use_state("")

	ui.call("sessions.agent_projects"):after(function(listing: any)
		sources:set(listing.sources or {})
	end, function(err: any)
		sources:set({})
		fail("settings.import.failed", err)
	end)

	local function open(path: string)
		local harness = agent:peek()
		sessions:set(nil)
		folder:set(path)
		ui.call("sessions.agent_sessions", { harness = harness, path = path }):after(function(listing: any)
			if folder:peek() == path and agent:peek() == harness then
				sessions:set(listing.sessions or {})
			end
		end, function(err: any)
			sessions:set({})
			fail("settings.import.failed", err)
		end)
	end

	local function import(id: string)
		if busy:peek() ~= "" then
			return
		end
		busy:set(id)
		ui.call("sessions.import", { harness = agent:peek(), id = id }):after(function(imported: any)
			busy:set("")
			route.open_session(imported.chatId)
		end, function(err: any)
			busy:set("")
			fail("settings.import.import_failed", err)
		end)
	end

	local folders = ui.computed(function(): { any }
		for _, source in sources:get() or {} do
			if source.harness == agent:get() then
				return source.projects
			end
		end
		return {}
	end)
	local conversations = ui.computed(function(): { any }
		return sessions:get() or {}
	end)

	local function folder_row(p: any): Node
		return ds.Settings.Row {
			label = p.name,
			description = p.path,
			truncate = true,
			control = ds.Button {
				size = "sm",
				on_click = function()
					open(p.path)
				end,
				ui.t("settings.import.open"),
			},
		}
	end

	local function session_row(s: any): Node
		return ds.Settings.Row {
			label = s.title,
			description = ui.t("settings.import.prompts", { n = s.promptCount }):get(),
			truncate = true,
			control = ds.Button {
				size = "sm",
				busy = function(): boolean
					return busy:get() == s.id
				end,
				on_click = function()
					import(s.id)
				end,
				ui.t("settings.import.action"),
			},
		}
	end

	local function by_path(p: any): string
		return p.path
	end
	local function by_id(s: any): string
		return s.id
	end

	local function picking(): boolean
		return folder:get() == ""
	end

	ui.effect(function()
		agent:get()
		folder:set("")
	end)

	return ds.Settings.Page {
		title = ui.t("settings.import.title"),
		description = ui.t("settings.import.description"),
		ds.Settings.Section {
			ds.Segmented { value = agent, label = ui.t("settings.import.agent"), options = AGENTS :: any },
		},
		ui.show(
			picking,
			ds.Settings.Section {
				title = ui.t("settings.import.folders"),
				ui.show(function(): boolean
					return sources:get() == nil
				end, note(ui.t("settings.import.loading"))),
				ui.show(function(): boolean
					return sources:get() ~= nil and #folders:get() == 0
				end, note(ui.t("settings.import.no_folders"))),
				ds.Settings.Each(folders, folder_row, { key = by_path }),
			}
		),
		ui.show(
			function(): boolean
				return not picking()
			end,
			ds.Settings.Section {
				title = ui.t("settings.import.conversations"),
				ds.Button {
					size = "sm",
					self = "start",
					on_click = function()
						folder:set("")
					end,
					ui.t("settings.import.back"),
				},
				ui.show(function(): boolean
					return sessions:get() == nil
				end, note(ui.t("settings.import.loading"))),
				ui.show(function(): boolean
					return sessions:get() ~= nil and #conversations:get() == 0
				end, note(ui.t("settings.import.no_sessions"))),
				ds.Settings.Each(conversations, session_row, { key = by_id }),
			}
		),
	}
end

return M
