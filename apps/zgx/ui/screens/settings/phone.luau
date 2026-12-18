-- Settings → Link phone: pairs the Zeren Android app with this computer, directly (src/phone_link.rs, docs/phone-link.md).
-- No account or server is involved; this page only shows the QR code, the code to compare, and the phones that are linked.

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
local upnp = ui.state("settings_phone_upnp", true)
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
		upnp:set(s.upnp ~= false)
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

local function act(name: string, arg: any?)
	host.call(name, arg):after(take, function(err: any)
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

local function phone_name(): string
	local s = status:get()
	return (s and s.phone) or ""
end

local function reach(): { any }
	local s = status:get()
	return if s then s.candidates or {} else {}
end

local function hint_list(): { any }
	local s = status:get()
	local out = {}
	for _, key in if s then s.hints or {} else {} do
		table.insert(out, { key = key })
	end
	if s and s.contact then
		table.insert(out, { key = "contact", contact = s.contact })
	end
	return out
end

local function mapping_text(): string
	local s = status:get()
	local m = s and s.mapping
	if not s or not s.upnp then
		return ui.t("settings.phone.net.off"):get()
	elseif not m or m.state == "off" then
		return ui.t("settings.phone.net.idle"):get()
	elseif m.state == "mapped" then
		return ui.t("settings.phone.net.mapped", { addr = m.external }):get()
	elseif m.state == "unavailable" then
		return ui.t(`settings.phone.net.why.{m.why}`):get()
	end
	return ui.t("settings.phone.net.trying"):get()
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
	act("phone.start")
end

local function device_row(d: any): Node
	local name = ui.state(`settings_phone_name:{d.id}`, d.name)
	return ds.Settings.Row {
		label = d.name,
		description = function(): string
			local seen = if d.seen then ui.t("settings.phone.devices.seen", { date = date(d.seen) }):get() else ui.t("settings.phone.devices.never"):get()
			return `{ui.t("settings.phone.devices.added", { date = date(d.added) }):get()} · {seen}`
		end,
		stacked = true,
		control = ui.row {
			w_full = true,
			gap = "$space.2",
			ds.TextField {
				value = name,
				name = ui.t("settings.phone.devices.name"),
				grow = 1,
				on_commit = function(text: string)
					if text ~= d.name then
						act("phone.rename", { id = d.id, name = text })
					end
				end,
			},
			button(ui.t("settings.phone.devices.revoke"), "ghost", function()
				act("phone.revoke", { id = d.id })
			end),
		},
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
						control = ui.show(when { "idle", "declined", "expired", "failed", "trusted" }, button(ui.t("settings.phone.start"), "primary", start)),
					}
				),
			},
		},
		ds.Settings.Section {
			ds.Settings.Group {
				ds.Settings.Row {
					label = ui.t("settings.phone.net.label"),
					description = ui.t("settings.phone.net.description"),
					control = ds.Switch {
						value = upnp,
						label = ui.t("settings.phone.net.label"),
						on_change = function(on: boolean)
							act("phone.set_upnp", { on = on })
						end,
					},
				},
				ds.Settings.Row {
					label = ui.t("settings.phone.net.state"),
					description = mapping_text,
				},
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
					act("phone.confirm", { accept = true })
				end),
				button(ui.t("settings.phone.verify.no"), "secondary", function()
					act("phone.confirm", { accept = false })
				end),
			},
		}),
		ui.show(when { "trusted" }, ds.Callout {
			tone = "success",
			title = ui.t("settings.phone.trusted.title"),
			body = function(): string
				local s = status:get()
				for _, d in if s then s.devices or {} else {} do
					if d.id == s.device then
						return ui.t("settings.phone.trusted.body", { phone = d.name }):get()
					end
				end
				return ""
			end,
		}),
		ui.show(when { "declined" }, ds.Callout { tone = "neutral", title = ui.t("settings.phone.declined") }),
		ui.show(when { "expired" }, ds.Callout { tone = "warning", title = ui.t("settings.phone.expired") }),
		ui.show(when { "failed" }, ds.Callout {
			tone = "warning",
			title = function(): string
				local s = status:get()
				return ui.t("settings.phone.failed", { why = (s and s.error) or "" }):get()
			end,
		}),
		ds.Settings.Section {
			title = ui.t("settings.phone.reach.label"),
			ui.each(ui.computed(reach), function(c: any): Node
				return ds.Settings.Row {
					label = c.addr,
					description = ui.t(`settings.phone.reach.{c.kind}`),
				}
			end, {
				key = function(c: any): string
					return c.addr
				end,
				w_full = true,
			}),
			ui.each(ui.computed(hint_list), function(h: any): Node
				return ui.text {
					if h.contact then ui.t(`settings.phone.contact.{h.contact}`) else ui.t(`settings.phone.hint.{h.key}`),
					literal = true,
					wrap = true,
					color = "$text.secondary",
					w_full = true,
				}
			end, {
				key = function(h: any): string
					return h.key
				end,
				w_full = true,
				gap = "$space.2",
			}),
		},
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
