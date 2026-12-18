local NAV = "#settings-nav"
local PAGE = "#settings-page"
local ENABLED = "screens/shell/presence.luau::discord_presence"
local SCOPE = "screens/shell/presence.luau::discord_presence_scope"

local function open(): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 900)
	app:frames(30)
	app:command("shell.settings")
	app:frames(20)
	app:click(`{NAV} >> role:tab "Discord"`)
	app:frames(30)
	return app
end

local function calls(app: any): { string }
	return (app:state("settings_stub_calls") :: any) or {}
end

local function count(app: any, entry: string): number
	local n = 0
	for _, c in calls(app) do
		if c == entry then
			n += 1
		end
	end
	return n
end

local function settle(app: any)
	app:wait('"never shown, only waited past"', { timeout_ms = 1500 })
	app:frames(20)
end

local function sent(app: any): any
	return app:state("settings_stub_discord_last")
end

test("Discord: it starts off, and nothing is sent until it's turned on", function()
	local app = open()
	expect(app:state(ENABLED)).to_be(false)
	settle(app)
	expect(count(app, "discord.set:on")).to_be(0)
	expect(count(app, "discord.set:off")).to_be(0)
	expect(app:has(`{PAGE} >> role:switch "Show activity on Discord"`)).to_be(true)
end)

test("Discord: turned on, it sends the choices, and without an open session no usage is invented", function()
	local app = open()
	app:click(`{PAGE} >> role:switch "Show activity on Discord"`)
	settle(app)
	expect(count(app, "discord.set:on") >= 1).to_be(true)
	local args = sent(app)
	expect(args.show_agent).to_be(true)
	expect(args.show_tokens).to_be(true)
	expect(args.show_cost).to_be(true)
	expect(args.show_elapsed).to_be(true)
	expect(args.scope).to_be("session")
	expect(args.input_tokens).to_be(nil)
	expect(args.cost).to_be(nil)
	expect(app:tree(PAGE)).to_contain("Waiting for Discord")
end)

test("Discord: Total sends the engine's recorded usage and the agent that used the most", function()
	local app = open()
	app:click(`{PAGE} >> role:switch "Show activity on Discord"`)
	settle(app)
	app:click(`{PAGE} >> role:radio "Total"`)
	settle(app)
	expect(app:state(SCOPE)).to_be("total")
	local args = sent(app)
	expect(args.input_tokens).to_be(1200000)
	expect(args.output_tokens).to_be(300000)
	expect(args.cost).to_be(12.5)
	expect(args.agent).to_be("Claude Code")
	expect(type(args.started)).to_be("number")
end)

test("Discord: what is switched off is sent as off, so the host leaves it out", function()
	local app = open()
	app:click(`{PAGE} >> role:switch "Show activity on Discord"`)
	settle(app)
	app:click(`{PAGE} >> role:switch "Estimated cost"`)
	app:click(`{PAGE} >> role:switch "Agent"`)
	settle(app)
	local args = sent(app)
	expect(args.show_cost).to_be(false)
	expect(args.show_agent).to_be(false)
	expect(args.show_tokens).to_be(true)
end)

test("Discord: turned off again, it tells the host once to clear the presence", function()
	local app = open()
	app:click(`{PAGE} >> role:switch "Show activity on Discord"`)
	settle(app)
	app:click(`{PAGE} >> role:switch "Show activity on Discord"`)
	settle(app)
	expect(count(app, "discord.set:off")).to_be(1)
end)

test("Discord: the options are out of reach until it's on", function()
	local app = open()
	local function line(label: string): string
		for l in app:tree(PAGE):gmatch("[^\n]+") do
			if l:find(`"{label}"`, 1, true) and l:find("switch", 1, true) then
				return l
			end
		end
		return ""
	end
	expect(line("Token usage"):find("disabled", 1, true) ~= nil).to_be(true)
	app:click(`{PAGE} >> role:switch "Show activity on Discord"`)
	settle(app)
	expect(line("Token usage"):find("disabled", 1, true) == nil).to_be(true)
end)
