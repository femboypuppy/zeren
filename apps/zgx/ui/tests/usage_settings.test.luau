local NAV = "#settings-nav"
local PAGE = "#settings-page"

local function open(): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 900)
	app:frames(30)
	app:command("shell.settings")
	app:frames(20)
	app:click(`{NAV} >> role:tab "Usage"`)
	app:frames(30)
	return app
end

local function asked(app: any, entry: string): boolean
	for _, c in (app:state("settings_stub_calls") :: any) or {} do
		if c == entry then
			return true
		end
	end
	return false
end

local function top(app: any, label: string): number
	for line in app:tree(PAGE):gmatch("[^\n]+") do
		if line:find(`"{label}"`, 1, true) then
			return tonumber(line:match(" %-?%d+,(%-?%d+) ")) :: number
		end
	end
	error(`no "{label}" on the Usage page`)
end

test("Usage: the totals, the models and the agents come from the engine's report", function()
	local app = open()
	expect(asked(app, "settings.engine:GetUsageReport:30")).to_be(true)
	local page = app:tree(PAGE)
	expect(page).to_contain("1.50M")
	expect(page).to_contain("$12.50")
	expect(page).to_contain("claude-opus-5-5")
	expect(page).to_contain("Claude Code")
end)

test("Usage: the model that used the most tokens is listed first", function()
	local app = open()
	expect(top(app, "claude-opus-5-5") < top(app, "claude-sonnet-5-5")).to_be(true)
	expect(top(app, "Claude Code") < top(app, "Codex")).to_be(true)
end)

test("Usage: another period asks the engine for its days, and All time asks for none", function()
	local app = open()
	app:click(`{PAGE} >> role:radio "7 days"`)
	app:frames(20)
	expect(asked(app, "settings.engine:GetUsageReport:7")).to_be(true)
	app:click(`{PAGE} >> role:radio "All time"`)
	app:frames(20)
	expect(asked(app, "settings.engine:GetUsageReport:all")).to_be(true)
end)
