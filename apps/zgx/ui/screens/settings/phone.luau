-- Settings → Link phone: pairs the Zeren Android app with this computer, peer to peer (src/phone_link.rs asks the engine, docs/phone-link.md).
-- No account is involved; this page shows the QR code, the code to compare, and the phones that are linked.

local host = require("@app/screens/settings/host")
local ds = require("@ds")
local toast = require("@ds/toast")
local search = require("@app/screens/settings/search")
local visits = require("@app/screens/settings/visits")

local M = {}

M.ID = "phone"
M.TITLE = "Link phone"

search.index(M.ID, ui.t("settings.phone.title"), ui.t("settings.phone.terms"), {
	{ key = "link", title = ui.t("settings.phone.start"), terms = ui.t("settings.phone.terms") },
	{ key = "phones", title = ui.t("settings.phone.devices.title"), terms = ui.t("settings.phone.terms") },
})

local status = ui.state("settings_phone_status", nil :: any)
local failed = ui.state("settings_phone_failed", false)
local notice = ui.state("settings_phone_notice", "")
local enabled = ui.state("settings_phone_enabled", true)
local beat = 0

local function stage(): string
	local s = status:get()
	return if s then s.stage else "idle"
end

local function listed(): { any }
	local s = status:get()
	return if s then s.devices or {} else {}
end

local load: () -> ()

local function take(s: any)
	ui.batch(function()
		failed:set(false)
		status:set(s)
		enabled:set(s.enabled ~= false)
	end)
	if s.stage == "waiting" or s.stage == "verifying" then
		beat += 1
		local mine = beat
		ui.after(1500, function()
			if mine == beat then
				load()
			end
		end)
	end
end

function load()
	host.call("phone.status"):after(take, function()
		failed:set(true)
	end)
end

local function act(name: string, arg: any?, done: (() -> ())?)
	host.call(name, arg):after(function(s: any)
		take(s)
		if done then
			done()
		end
	end, function(err: any)
		toast.show { title = ui.t("settings.phone.devices.couldnt"):get(), body = if type(err) == "table" then tostring(err.message) else tostring(err), tone = "danger" }
	end)
end

local function date(t: number): string
	return os.date("%Y-%m-%d", t) :: string
end

local function minutes(): number
	local s = status:get()
	return math.max(1, math.ceil(((s and s.expires_in) or 0) / 60))
end

local function request_id(): string
	local s = status:get()
	return (s and s.request) or ""
end

local function phone_name(): string
	local s = status:get()
	return (s and s.phone) or ""
end

local function when(stages: { string }): () -> boolean
	return function(): boolean
		return table.find(stages, stage()) ~= nil
	end
end

local function button(label: Message, tone: string, on_click: () -> ()): Node
	return ds.Button { tone = tone :: any, size = "sm", on_click = on_click, label }
end

local function start()
	notice:set("")
	act("phone.start")
end

local function device_row(d: any): Node
	return ds.Settings.Row {
		label = d.name,
		description = function(): string
			local seen = if d.connected then ui.t("settings.phone.devices.connected"):get() elseif d.seen then ui.t("settings.phone.devices.seen", { date = date(d.seen) }):get() else ui.t("settings.phone.devices.never"):get()
			return `{ui.t("settings.phone.devices.added", { date = date(d.added) }):get()} · {seen}`
		end,
		control = button(ui.t("settings.phone.devices.revoke"), "ghost", function()
			act("phone.revoke", { id = d.id })
		end),
	}
end

function M.view(): Node
	visits.once("phone", load)
	return ds.Settings.Page {
		title = ui.t("settings.phone.title"),
		ui.show(function(): boolean
			return failed:get() and status:get() == nil
		end, ds.Callout {
			tone = "warning",
			title = ui.t("settings.phone.unavailable"),
			action = { label = ui.t("common.retry") :: any, on_click = load },
		}),
		ds.Settings.Section {
			ds.Settings.Group {
				search.anchor(
					"link",
					ds.Settings.Row {
						label = ui.t("settings.phone.title"),
						description = ui.t("settings.phone.intro"),
						control = ui.show(when { "idle", "failed" }, button(ui.t("settings.phone.start"), "primary", start)),
					}
				),
			},
		},
		ds.Settings.Section {
			ds.Settings.Group {
				ds.Settings.Row {
					label = ui.t("settings.phone.enabled.label"),
					description = ui.t("settings.phone.enabled.description"),
					control = ds.Switch {
						value = enabled,
						label = ui.t("settings.phone.enabled.label"),
						on_change = function(on: boolean)
							act("phone.enable", { on = on })
						end,
					},
				},
				ui.show(function(): boolean
					return enabled:get()
				end, ds.Settings.Row {
					label = ui.t("settings.phone.online.label"),
					description = function(): string
						local s = status:get()
						return if s and s.online then ui.t("settings.phone.online.yes"):get() else ui.t("settings.phone.online.no"):get()
					end,
				}),
			},
		},
		ui.show(when { "waiting" }, ds.Settings.Section {
			title = ui.t("settings.phone.waiting.title"),
			ui.row {
				w_full = true,
				gap = "$space.4",
				items = "center",
				ui.div {
					role = "img",
					label = ui.t("settings.phone.waiting.image"),
					w = 240,
					h = 240,
					shrink = 0,
					rounded = "$radius.md",
					ui.image {
						src = function(): string?
							local s = status:get()
							return if s then s.qr else nil
						end,
						w_full = true,
						h_full = true,
						fit = "contain",
					},
				},
				ui.column {
					grow = 1,
					basis = 0,
					gap = "$space.3",
					ui.text {
						function(): string
							return ui.t("settings.phone.waiting.body", { minutes = minutes() }):get()
						end,
						literal = true,
						wrap = true,
						color = "$text.secondary",
					},
					ui.show(function(): boolean
						local s = status:get()
						return s ~= nil and s.lan_only == true
					end, ui.text { ui.t("settings.phone.waiting.lan_only"), literal = true, wrap = true, color = "$text.secondary" }),
					button(ui.t("settings.phone.cancel"), "secondary", function()
						act("phone.cancel")
					end),
				},
			},
		}),
		ui.show(when { "verifying" }, ds.Settings.Section {
			title = ui.t("settings.phone.verify.title"),
			ds.Callout {
				tone = "info",
				title = function(): string
					local s = status:get()
					return (s and s.code) or ""
				end,
				body = function(): string
					return ui.t("settings.phone.verify.body", { phone = phone_name() }):get()
				end,
			},
			ui.row {
				gap = "$space.2",
				button(ui.t("settings.phone.verify.yes"), "primary", function()
					act("phone.confirm", { accept = true, id = request_id() }, function()
						notice:set("trusted")
					end)
				end),
				button(ui.t("settings.phone.verify.no"), "secondary", function()
					act("phone.confirm", { accept = false, id = request_id() }, function()
						notice:set("declined")
					end)
				end),
			},
		}),
		ui.show(function(): boolean
			return notice:get() == "trusted" and stage() == "idle"
		end, ds.Callout {
			tone = "success",
			title = ui.t("settings.phone.trusted.title"),
			body = function(): string
				local devices = listed()
				local last = devices[#devices]
				return if last then ui.t("settings.phone.trusted.body", { phone = last.name }):get() else ""
			end,
		}),
		ui.show(function(): boolean
			return notice:get() == "declined" and stage() == "idle"
		end, ds.Callout { tone = "neutral", title = ui.t("settings.phone.declined") }),
		ui.show(when { "failed" }, ds.Callout {
			tone = "warning",
			title = function(): string
				local s = status:get()
				return ui.t("settings.phone.failed", { why = (s and s.error) or "" }):get()
			end,
		}),
		search.anchor(
			"phones",
			ds.Settings.Section {
				title = ui.t("settings.phone.devices.title"),
				ui.show(function(): boolean
					return #listed() == 0
				end, ui.text { ui.t("settings.phone.devices.empty"), literal = true, color = "$text.secondary" }),
				ui.each(ui.computed(listed), device_row, {
					key = function(d: any): string
						return d.id
					end,
					w_full = true,
				}),
			}
		),
	}
end

return M
