local NAV = "#settings-nav"
local PAGE = "#settings-page"
local STAGE = "settings_stub_phone_stage"

local function open(): any
	local app = mount("shell_fixture.luau")
	app:resize(1200, 900)
	app:frames(30)
	app:command("shell.settings")
	app:frames(20)
	app:click(`{NAV} >> role:tab "Link phone"`)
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

local function start(app: any)
	app:click(`{PAGE} >> role:button "Link a phone"`)
	app:frames(30)
end

test("Link phone: the page says the phone talks to this computer directly, and nothing is linked yet", function()
	local app = open()
	local page = app:tree(PAGE)
	expect(page).to_contain("Connect the Zeren Android app straight to this computer")
	expect(page).to_contain("No phones are linked yet.")
	expect(app:has(`{PAGE} >> role:button "Link a phone"`)).to_be(true)
end)

test("Link phone: Link a phone shows the QR code, where the phone connects, and why it might not", function()
	local app = open()
	start(app)
	expect(asked(app, "phone.start")).to_be(true)
	expect(app:has(`{PAGE} >> role:img "Pairing QR code"`)).to_be(true)
	local page = app:tree(PAGE)
	expect(page).to_contain("Scan this code with the Zeren Android app")
	expect(page).to_contain("192.168.1.20:4000")
	expect(page).to_contain("Same local network")
	expect(page).to_contain("Every address here is private")
	expect(page).to_contain("No phone has reached this computer yet")
end)

test("Link phone: Cancel takes the code away and nothing is linked", function()
	local app = open()
	start(app)
	app:click(`{PAGE} >> role:button "Cancel"`)
	app:frames(30)
	expect(asked(app, "phone.cancel")).to_be(true)
	expect(app:has(`{PAGE} >> role:img "Pairing QR code"`)).to_be(false)
	expect(app:tree(PAGE)).to_contain("No phones are linked yet.")
end)

test("Link phone: a phone that scanned it shows the code to compare, and only Yes links it", function()
	local app = open()
	start(app)
	app:set_state(STAGE, "verifying")
	expect(app:wait('role:button "Codes match, link phone"', { timeout_ms = 5000 })).to_be(true)
	local page = app:tree(PAGE)
	expect(page).to_contain("123 456")
	expect(page).to_contain("Pixel 9 wants to link")
	expect(app:tree(PAGE)).never.to_contain("Phone linked")
	app:click(`{PAGE} >> role:button "Codes match, link phone"`)
	app:frames(30)
	expect(asked(app, "phone.confirm:true")).to_be(true)
	local after = app:tree(PAGE)
	expect(after).to_contain("Phone linked")
	expect(after).to_contain("Pixel 9 can now reach this computer")
	expect(after).never.to_contain("No phones are linked yet.")
end)

test("Link phone: different codes link nothing", function()
	local app = open()
	start(app)
	app:set_state(STAGE, "verifying")
	app:wait('role:button "They differ"', { timeout_ms = 5000 })
	app:click(`{PAGE} >> role:button "They differ"`)
	app:frames(30)
	expect(asked(app, "phone.confirm:false")).to_be(true)
	expect(app:tree(PAGE)).to_contain("Nothing was linked.")
	expect(app:tree(PAGE)).to_contain("No phones are linked yet.")
end)

test("Link phone: a linked phone can be renamed and revoked", function()
	local app = open()
	start(app)
	app:set_state(STAGE, "verifying")
	app:wait('role:button "Codes match, link phone"', { timeout_ms = 5000 })
	app:click(`{PAGE} >> role:button "Codes match, link phone"`)
	app:frames(30)
	app:type(`{PAGE} >> role:textbox "Phone name"`, "Work phone")
	app:key("Enter")
	app:frames(30)
	local renamed = false
	for _, c in (app:state("settings_stub_calls") :: any) or {} do
		if c:find("phone.rename:", 1, true) == 1 and c:find("Work phone", 1, true) then
			renamed = true
		end
	end
	expect(renamed).to_be(true)
	app:click(`{PAGE} >> role:button "Revoke"`)
	app:frames(30)
	expect(asked(app, "phone.revoke:aa11bb22cc33dd44")).to_be(true)
	expect(app:tree(PAGE)).to_contain("No phones are linked yet.")
end)

test("Link phone: the router port forward is explained, can be turned off, and says when no router answered", function()
	local app = open()
	local page = app:tree(PAGE)
	expect(page).to_contain("Open a port on my router automatically")
	expect(page).to_contain("No router answered")
	app:click(`{PAGE} >> role:switch "Open a port on my router automatically"`)
	app:frames(30)
	expect(asked(app, "phone.set_upnp:false")).to_be(true)
	expect(app:tree(PAGE)).to_contain("Off. Phones outside your network")
end)
