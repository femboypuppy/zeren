-- A voice call with Zeren: the button in the sidebar's foot, and the panel with the orb and what is being said. The call itself runs in the engine (a Codex voice session whose tools read and message your chats); src/voice_call.rs starts it and feeds this state.

local ds = require("@ds")
local locale = require("@ds/locale")

local M = {}

local call = ui.shared("voice_call", { phase = "idle", muted = false, caption = "", role = "", work = "idle", playing = false } :: any)
-- The big view is up (true) or brought down to the dot (false).
local expanded = ui.state("voice_call_expanded", false)

local ORB = 200

-- The orb the phone apps draw: lines and dots stepped by src/voice_call.rs and painted here.
local orb = ui.shared("voice_call_orb", { size = 0, lines = {}, dots = {} } :: any)

-- Shade 0..1 is how far the mark is from the text colour; on a dark window the text is light, so it flips.
local function ink(shade: number, alpha: number, dark: boolean): string
	local g = math.clamp(if dark then 1 - shade else shade, 0, 1)
	local byte = math.floor(g * 255 + 0.5)
	return string.format("#%02x%02x%02x%02x", byte, byte, byte, math.floor(math.clamp(alpha, 0, 1) * 255 + 0.5))
end

local function dark_window(): boolean
	local text = ui.theme.get("text.primary")
	local red = if type(text) == "string" then tonumber(string.sub(text, 2, 3), 16) else nil
	return (red or 255) > 127
end

local function state_of(c: any): string
	if c.phase == "starting" then
		return "connecting"
	elseif c.muted then
		return "muted"
	elseif c.playing then
		return "speaking"
	elseif c.work == "working" then
		return "working"
	elseif c.work == "waiting" then
		return "waiting"
	end
	return "listening"
end

local function Orb(size: number, id: string): Node
	return ui.canvas {
		id = id,
		role = "img",
		label = function(): string
			return locale.s(`shell.voice.state.{state_of(call:get())}`)
		end,
		w = size,
		h = size,
		shrink = 0,
		draw = function(c: any, w: number, h: number)
			local f: any = orb:get()
			if f.size <= 0 then
				return
			end
			local k = math.min(w, h) / f.size
			local ox, oy = (w - f.size * k) / 2, (h - f.size * k) / 2
			local dark = dark_window()
			local lines: { number } = f.lines
			for i = 1, #lines - 6, 7 do
				c:line(ox + lines[i] * k, oy + lines[i + 1] * k, ox + lines[i + 2] * k, oy + lines[i + 3] * k, ink(lines[i + 5], lines[i + 6], dark), lines[i + 4] * k)
			end
			local dots: { number } = f.dots
			for i = 1, #dots - 4, 5 do
				c:circle(ox + dots[i] * k, oy + dots[i + 1] * k, dots[i + 2] * k, ink(dots[i + 3], dots[i + 4], dark))
			end
		end,
	}
end

local function fail_text(code: string?): string?
	if code == nil or code == "ended" then
		return nil
	end
	local known = {
		chatgptRequired = true, nativeRuntimeUnavailable = true, busy = true, offline = true,
		deviceUnavailable = true, microphonePermissionDenied = true, unsupported = true, wrongHarness = true, disabled = true,
	}
	return locale.s(`shell.voice.error.{if known[code] then code else "failed"}`)
end

local function status_text(): string
	local c: any = call:get()
	return fail_text(c.error) or locale.s(`shell.voice.state.{state_of(c)}`)
end

local function caption_text(c: any): string
	if c.caption ~= "" then
		return c.caption
	end
	return if c.phase == "live" then locale.s("shell.voice.hint") else ""
end

local function end_call()
	local c: any = call:peek()
	if c.phase ~= "idle" then
		ui.invoke("voice.stop", {})
	else
		ui.invoke("voice.dismiss", {})
	end
	expanded:set(false)
end

local function mute_button(): Node
	return ui.show(function(): boolean
		return not call:get().muted
	end, ds.Button {
		id = "voice-mute",
		tone = "ghost",
		size = "sm",
		on_click = function()
			ui.invoke("voice.mute", { on = true })
		end,
		locale.t("shell.voice.mute"),
	}, ds.Button {
		id = "voice-unmute",
		tone = "ghost",
		size = "sm",
		on_click = function()
			ui.invoke("voice.mute", { on = false })
		end,
		locale.t("shell.voice.unmute"),
	})
end

-- The big view: the orb, what is being said, and the controls. Nothing outside it ends the call.
local function card(): Node
	return ui.column {
		id = "voice-card",
		w = 380,
		items = "center",
		gap = "$space.3",
		p = "$space.4",
		pointer_events = "auto",
		bg = "$zeren.dialog.solid",
		rounded = "$zeren.dialog.radius",
		shadow = "$zeren.dialog.shadow",
		ui.row {
			w_full = true,
			justify = "end",
			ds.IconButton {
				id = "voice-minimize",
				label = locale.t("shell.voice.minimize") :: any,
				icon = "alt-arrow-down",
				tone = "quiet",
				size = "sm",
				on_click = function()
					expanded:set(false)
				end,
			},
		},
		Orb(ORB, "voice-orb"),
		ui.text {
			status_text,
			id = "voice-status",
			literal = true,
			weight = "$font.weight.medium",
			color = function(): string
				return if fail_text(call:get().error) then "$danger" else "$text.primary"
			end,
		},
		ui.div {
			w_full = true,
			min_h = 56,
			items = "center",
			ui.text {
				function(): string
					return caption_text(call:get())
				end,
				id = "voice-caption",
				literal = true,
				wrap = true,
				align = "center",
				text_size = "$font.size.sm",
				color = function(): string
					return if call:get().role == "user" then "$text.secondary" else "$text.tertiary"
				end,
			},
		},
		ui.row {
			gap = "$space.2",
			ui.show(function(): boolean
				return call:get().phase ~= "idle"
			end, mute_button()),
			ds.Button {
				id = "voice-end",
				tone = "danger",
				size = "sm",
				on_click = end_call,
				locale.t("shell.voice.end"),
			},
		},
	}
end

-- The small view: a dot that moves with the call, a line of what is being said, and the controls. Click it to bring the big view back.
local function dock(): Node
	return ui.row {
		id = "voice-dock",
		items = "center",
		gap = "$space.2",
		h = 48,
		pl = "$space.2",
		pr = "$space.1",
		max_w = 420,
		pointer_events = "auto",
		bg = "$zeren.dialog.solid",
		rounded = "$radius.full",
		shadow = "$zeren.dialog.shadow",
		ui.row {
			id = "voice-dock-open",
			role = "button",
			label = locale.t("shell.voice.expand") :: any,
			items = "center",
			gap = "$space.2",
			min_w = 0,
			grow = 1,
			cursor = "pointer",
			on_click = function()
				expanded:set(true)
			end,
			Orb(32, "voice-dot"),
			ui.text {
				function(): string
					local c: any = call:get()
					local said = if c.caption ~= "" then c.caption else status_text()
					return said
				end,
				id = "voice-dock-text",
				literal = true,
				truncate = true,
				min_w = 0,
				text_size = "$font.size.sm",
				color = function(): string
					return if call:get().role == "user" then "$text.secondary" else "$text.primary"
				end,
			},
		},
		ds.IconButton {
			id = "voice-dock-end",
			label = locale.t("shell.voice.end") :: any,
			icon = "close",
			tone = "quiet",
			size = "sm",
			on_click = end_call,
		},
	}
end

-- Floats over everything at the bottom of the window while there is a call (or a reason one ended), so Zeren stays usable around it.
function M.Layer(): Node
	return ui.show(function(): boolean
		local c: any = call:get()
		return c.phase ~= "idle" or fail_text(c.error) ~= nil
	end, ui.column {
		id = "voice-layer",
		absolute = true,
		left = 0,
		right = 0,
		bottom = 16,
		items = "center",
		pointer_events = "none",
		ui.show(function(): boolean
			return expanded:get()
		end, card(), dock()),
	})
end

-- The sidebar's foot: starts a call, or brings the call's view up or down.
function M.Button(): Node
	return ds.IconButton {
		id = "sidebar-voice",
		label = locale.t("shell.voice.start") :: any,
		icon = "microphone",
		tone = "quiet",
		size = "sm",
		lit = function(): boolean
			return call:get().phase ~= "idle"
		end,
		on_click = function()
			if call:peek().phase == "idle" then
				expanded:set(true)
				ui.invoke("voice.start", {})
			else
				expanded:set(not expanded:peek())
			end
		end,
	}
end

return M
