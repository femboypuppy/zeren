-- Settings → Usage: what the agents on this device have spent, from the engine's local usage ledger (GetUsageReport).

local host = require("@app/screens/settings/host")
local ds = require("@ds")
local Chart = require("@ds/chart")
local Stat = require("@ds/stat")
local search = require("@app/screens/settings/search")
local visits = require("@app/screens/settings/visits")

local M = {}

M.ID = "usage"
M.TITLE = "Usage"

search.index(M.ID, ui.t("settings.usage.title"), ui.t("settings.usage.terms"), {
	{ key = "range", title = ui.t("settings.usage.range.label"), terms = ui.t("settings.usage.range.terms") },
	{ key = "daily", title = ui.t("settings.usage.daily"), terms = ui.t("settings.usage.terms") },
	{ key = "models", title = ui.t("settings.usage.models"), terms = ui.t("settings.usage.terms") },
	{ key = "providers", title = ui.t("settings.usage.providers"), terms = ui.t("settings.usage.terms") },
})

local range = ui.persist("settings_usage_range", 30)
local report = ui.state("settings_usage_report", nil :: any)
local failed = ui.state("settings_usage_failed", false)

local function load()
	local days = range:peek()
	host.call("settings.engine", { method = "GetUsageReport", params = if days > 0 then { days = days } else {} }):after(function(r: any)
		ui.batch(function()
			failed:set(false)
			report:set(r)
		end)
	end, function()
		failed:set(true)
	end)
end

local loaded_for = range:peek()
ui.effect(function()
	local days = range:get()
	if days ~= loaded_for then
		loaded_for = days
		ui.after(0, load)
	end
end)

local function short(n: number): string
	if n >= 1e9 then
		return string.format("%.2fB", n / 1e9)
	elseif n >= 1e6 then
		return string.format("%.2fM", n / 1e6)
	elseif n >= 1e4 then
		return string.format("%.1fK", n / 1e3)
	end
	return tostring(math.floor(n + 0.5))
end

local function hours(ms: number): string
	local m = math.floor(ms / 60000)
	return if m >= 60 then string.format("%dh %dm", m // 60, m % 60) else `{m}m`
end

local function totals(): any
	local r = report:get()
	return if r then r.totals else nil
end

local function tokens_of(t: any): number
	return if t then (t.inputTokens or 0) + (t.outputTokens or 0) else 0
end

local function cost_of(t: any): string
	return if t and type(t.costUsd) == "number" then string.format("$%.2f", t.costUsd) else "—"
end

local function stat(key: string, value: () -> string, label: Message): Node
	return ui.div {
		id = `usage-{key}`,
		grow = 1,
		basis = 0,
		min_w = 0,
		Stat {
			value = value,
			label = function(): string
				return label:get()
			end,
		},
	}
end

local function chart_data(): any
	local r = report:get()
	local list = {}
	for _, d in if r then r.days or {} else {} do
		table.insert(list, d)
	end
	table.sort(list, function(a: any, b: any): boolean
		return a.label < b.label
	end)
	local x, values, hi = {}, {}, 1
	for _, d in list do
		table.insert(x, string.sub(d.label, 6))
		local n = tokens_of(d.totals)
		table.insert(values, n)
		hi = math.max(hi, n)
	end
	local ticks, labels = {}, {}
	for i = 0, 3 do
		local v = hi * i / 3
		table.insert(ticks, v)
		table.insert(labels, short(v))
	end
	return {
		type = "bar",
		x = x,
		series = { { name = "tokens", values = values } },
		yaxis = { lo = 0, hi = hi, ticks = ticks, labels = labels },
	}
end

local function groups(key: string): State<{ any }>
	return ui.computed(function(): { any }
		local r = report:get()
		local out = {}
		for _, g in if r then r[key] or {} else {} do
			table.insert(out, g)
		end
		table.sort(out, function(a: any, b: any): boolean
			return tokens_of(a.totals) > tokens_of(b.totals)
		end)
		return out
	end)
end

local models = groups("byModel")
local providers = groups("byProvider")

local function listing(items: State<{ any }>): Node
	return ui.each(items, function(g: any): Node
		return ds.Settings.Row {
			label = g.label,
			description = `{cost_of(g.totals)} · {g.totals.turns or 0}`,
			control = ui.text { short(tokens_of(g.totals)), literal = true, tabular = true, color = "$text.secondary" },
		}
	end, {
		key = function(g: any): string
			return g.label
		end,
		w_full = true,
	})
end

function M.view(): Node
	visits.once("usage", load)
	return ds.Settings.Page {
		title = ui.t("settings.usage.title"),
		ds.Settings.Section {
			ds.Settings.Group {
				search.anchor(
					"range",
					ds.Settings.Row {
						label = ui.t("settings.usage.range.label"),
						control = ds.Segmented {
							value = range,
							label = ui.t("settings.usage.range.label"),
							options = {
								{ value = 7, label = ui.t("settings.usage.range.week") },
								{ value = 30, label = ui.t("settings.usage.range.month") },
								{ value = 90, label = ui.t("settings.usage.range.quarter") },
								{ value = 0, label = ui.t("settings.usage.range.all") },
							} :: any,
						},
					}
				),
			},
		},
		ui.show(function(): boolean
			return failed:get() and report:get() == nil
		end, ds.Callout {
			tone = "warning",
			title = ui.t("settings.usage.failed.title"),
			body = ui.t("settings.usage.failed.body"),
			action = {
				label = ui.t("common.retry") :: any,
				on_click = load,
			},
		}),
		ds.Settings.Section {
			ui.row {
				w_full = true,
				gap = "$space.4",
				stat("tokens", function(): string
					return short(tokens_of(totals()))
				end, ui.t("settings.usage.tokens")),
				stat("cost", function(): string
					return cost_of(totals())
				end, ui.t("settings.usage.cost")),
				stat("turns", function(): string
					local t = totals()
					return tostring(if t then t.turns or 0 else 0)
				end, ui.t("settings.usage.turns")),
				stat("active", function(): string
					local t = totals()
					return hours(if t then t.activeMs or 0 else 0)
				end, ui.t("settings.usage.active")),
			},
		},
		ds.Settings.Section {
			title = ui.t("settings.usage.daily"),
			search.anchor("daily", Chart { data = chart_data, height = 180, label = ui.t("settings.usage.daily"):get() }),
		},
		ds.Settings.Section {
			title = ui.t("settings.usage.models"),
			search.anchor("models", ds.Settings.Group { listing(models) }),
		},
		ds.Settings.Section {
			title = ui.t("settings.usage.providers"),
			search.anchor("providers", ds.Settings.Group { listing(providers) }),
		},
	}
end

return M
