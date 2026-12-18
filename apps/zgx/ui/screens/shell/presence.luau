-- Discord Rich Presence: the choices (Settings → Discord) and the beat that sends them to the host (src/discord.rs).
-- Only the agent's name, the numbers the user switched on and a start time are ever sent; nothing else is read here.

local sessions = require("@account/sessions")
local route = require("@app/screens/shell/route")
local host = require("@app/screens/settings/host")

local M = {}

M.enabled = ui.persist("discord_presence", false)
M.show_agent = ui.persist("discord_presence_agent", true)
M.show_tokens = ui.persist("discord_presence_tokens", true)
M.show_cost = ui.persist("discord_presence_cost", true)
M.show_elapsed = ui.persist("discord_presence_elapsed", true)
M.scope = ui.persist("discord_presence_scope", "session")
M.status = ui.state("discord_presence_status", "off")

local PERIOD = 20 * 1000
local opened = os.time()
local was_on = false

local function open_chat(): sessions.Chat?
	local id = route.chat:peek().session
	if not id then
		return nil
	end
	for _, c in sessions.now:peek().chats do
		if c.id == id then
			return c
		end
	end
	return nil
end

local function tokens_of(t: any): number
	return (t.inputTokens or 0) + (t.outputTokens or 0)
end

-- What the engine's ledger knows, as the host's arguments. A number the ledger doesn't have is left out, never zero.
function M.arguments(report: any?, chat: sessions.Chat?): { [string]: any }
	local args: { [string]: any } = {
		enabled = true,
		show_agent = M.show_agent:peek(),
		show_tokens = M.show_tokens:peek(),
		show_cost = M.show_cost:peek(),
		show_elapsed = M.show_elapsed:peek(),
		scope = M.scope:peek(),
		working = chat ~= nil and chat.status == "working",
		started = opened,
	}
	local totals = if report then report.totals else nil
	if totals and (totals.reportedTurns or 0) > 0 then
		args.input_tokens = totals.inputTokens
		args.output_tokens = totals.outputTokens
	end
	if totals and type(totals.costUsd) == "number" then
		args.cost = totals.costUsd
	end
	if report then
		local top: any = nil
		for _, g in report.byProvider or {} do
			if not top or tokens_of(g.totals) > tokens_of(top.totals) then
				top = g
			end
		end
		if top then
			args.agent = top.label
		end
		if M.scope:peek() == "session" and type(report.firstRecordedAt) == "number" then
			args.started = math.floor(report.firstRecordedAt / 1000)
		end
	end
	return args
end

local function send(args: { [string]: any })
	host.call("discord.set", args):after(function(s: any)
		M.status:set(s)
	end, function()
		M.status:set("off")
	end)
end

local function push()
	if not M.enabled:peek() then
		if was_on then
			was_on = false
			send({ enabled = false })
		end
		return
	end
	was_on = true
	local chat = open_chat()
	local session = M.scope:peek() == "session"
	if session and not chat then
		send(M.arguments(nil, nil))
		return
	end
	host.call("settings.engine", { method = "GetUsageReport", params = if session and chat then { chatId = chat.id } else {} }):after(function(r: any)
		send(M.arguments(r, chat))
	end, function()
		send(M.arguments(nil, chat))
	end)
end
M.push = push

local change = 0
ui.effect(function()
	M.enabled:get()
	M.show_agent:get()
	M.show_tokens:get()
	M.show_cost:get()
	M.show_elapsed:get()
	M.scope:get()
	change += 1
	local mine = change
	ui.after(800, function()
		if mine == change then
			push()
		end
	end)
end)

local beat_gen = ui.state("discord_presence_beat_gen", 0)
beat_gen:set(beat_gen:peek() + 1)
local my_beat = beat_gen:peek()
local function beat()
	ui.after(PERIOD, function()
		if beat_gen:peek() ~= my_beat then
			return
		end
		push()
		beat()
	end)
end
beat()

return M
