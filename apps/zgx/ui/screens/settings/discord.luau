-- Settings → Discord: what Zeren shows as your Discord activity (src/discord.rs, docs/discord-presence.md).

local host = require("@app/screens/settings/host")
local ds = require("@ds")
local presence = require("@app/screens/shell/presence")
local search = require("@app/screens/settings/search")
local visits = require("@app/screens/settings/visits")

local M = {}

M.ID = "discord"
M.TITLE = "Discord"

search.index(M.ID, ui.t("settings.discord.title"), ui.t("settings.discord.terms"), {
	{ key = "enabled", title = ui.t("settings.discord.enabled.label"), terms = ui.t("settings.discord.enabled.terms") },
	{ key = "agent", title = ui.t("settings.discord.agent.label"), section = ui.t("settings.discord.show_section"), terms = ui.t("settings.discord.agent.terms") },
	{ key = "tokens", title = ui.t("settings.discord.tokens.label"), section = ui.t("settings.discord.show_section"), terms = ui.t("settings.discord.tokens.terms") },
	{ key = "cost", title = ui.t("settings.discord.cost.label"), section = ui.t("settings.discord.show_section"), terms = ui.t("settings.discord.cost.terms") },
	{ key = "elapsed", title = ui.t("settings.discord.elapsed.label"), section = ui.t("settings.discord.show_section"), terms = ui.t("settings.discord.elapsed.terms") },
	{ key = "scope", title = ui.t("settings.discord.scope.label"), section = ui.t("settings.discord.show_section"), terms = ui.t("settings.discord.scope.terms") },
})

local function refresh()
	host.call("discord.status"):after(function(s: any)
		presence.status:set(s)
	end, function() end)
end

local function row(key: string, props: any): Node
	return search.anchor(
		key,
		ui.div {
			w_full = true,
			opacity = function()
				return if presence.enabled:get() then 1 else "$zeren.disabled"
			end,
			disabled = function()
				return not presence.enabled:get()
			end,
			ds.Settings.Row(props),
		}
	)
end

local function switch(key: string, value: State<boolean>): Node
	return row(key, {
		label = ui.t(`settings.discord.{key}.label`),
		description = ui.t(`settings.discord.{key}.description`),
		control = ds.Switch { value = value, label = ui.t(`settings.discord.{key}.label`) },
	})
end

function M.view(): Node
	visits.once("discord", refresh)
	return ds.Settings.Page {
		title = ui.t("settings.discord.title"),
		ds.Settings.Section {
			ds.Settings.Group {
				search.anchor(
					"enabled",
					ds.Settings.Row {
						label = ui.t("settings.discord.enabled.label"),
						description = ui.t("settings.discord.enabled.description"),
						control = ds.Switch { value = presence.enabled, label = ui.t("settings.discord.enabled.label") },
					}
				),
				ui.show(function(): boolean
					return presence.enabled:get()
				end, ds.Settings.Row {
					label = ui.t("settings.discord.status.label"),
					description = function(): string
						return ui.t(`settings.discord.status.{presence.status:get()}`):get()
					end,
				}),
			},
		},
		ds.Settings.Section {
			title = ui.t("settings.discord.show_section"),
			ds.Settings.Group {
				switch("agent", presence.show_agent),
				switch("tokens", presence.show_tokens),
				switch("cost", presence.show_cost),
				switch("elapsed", presence.show_elapsed),
				row("scope", {
					label = ui.t("settings.discord.scope.label"),
					description = ui.t("settings.discord.scope.description"),
					control = ds.Segmented {
						value = presence.scope,
						label = ui.t("settings.discord.scope.label"),
						options = {
							{ value = "session", label = ui.t("settings.discord.scope.session") },
							{ value = "total", label = ui.t("settings.discord.scope.total") },
						} :: any,
					},
				}),
			},
		},
	}
end

return M
