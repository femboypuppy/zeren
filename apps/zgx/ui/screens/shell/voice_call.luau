-- A voice call with Zeren: the button in the sidebar's foot, and the panel with the orb and what is being said. The call itself runs in the engine (a Codex voice session whose tools read and message your chats); src/voice_call.rs starts it and feeds this state.

local ds = require("@ds")
local locale = require("@ds/locale")
local material = require("@ds/material")
local motion = require("@ds/motion")
local fit = require("@app/screens/shell/fit")
local route = require("@app/screens/shell/route")
local view = require("@app/screens/shell/view")

local M = {}

local call = ui.shared("voice_call", { phase = "idle", muted = false, caption = "", role = "", work = "idle", playing = false } :: any)
-- The big view is up (true) or brought down to the island (false).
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

-- The big view shows when asked for, and to say why a call didn't work: the island has no room for a sentence.
local function is_big(): boolean
	return expanded:get() or fail_text(call:get().error) ~= nil
end

-- The sidebar's foot, where the island lives, isn't on screen.
local function no_foot(): boolean
	return view.collapsed:get() or not fit.current:get().sidebar or route.current:get().name == "settings"
end

-- Grows out of the voice button at its lower left, and goes back into it.
local function pop(): { [string]: any }
	return {
		enter = motion.transition { opacity = { 0, 1 }, scale = { 0.3, 1 }, duration = 320, ease = "outBack(1.4)" },
		exit = motion.transition { opacity = 0, scale = 0.3, duration = 160, ease = "inQuad" },
	}
end

-- Frosted over what it floats on, as the command palette is.
local function floating(p: { [any]: any }): { [any]: any }
	p.bg = material.pick("$zeren.dialog.tint", "$zeren.dialog.solid")
	p.backdrop_blur = function()
		return if material.see_through() then "$zeren.menu.blur" else 0
	end
	p.border = 1
	p.border_color = "$border"
	p.shadow = "$zeren.dialog.shadow"
	return p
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
	return ui.column(floating {
		id = "voice-card",
		w = 380,
		origin = { 0.15, 1 },
		items = "center",
		gap = "$space.3",
		p = "$space.4",
		pointer_events = "auto",
		rounded = "$zeren.dialog.radius",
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
					if call:peek().phase == "idle" then
						end_call()
					else
						expanded:set(false)
					end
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
	})
end

-- The newest words of what is being said: a long line runs out at its front.
local function said(): Node
	local clip, text = ui.ref(), ui.ref()
	return ui.row {
		ref = clip,
		grow = 1,
		min_w = 0,
		overflow = "hidden",
		justify = "end",
		fade_x = function(): { number }
			return { if (text.width or 0) > (clip.width or 0) + 0.5 then 16 else 0, 0 }
		end,
		ui.text {
			function(): string
				local c: any = call:get()
				return if c.caption ~= "" then (string.gsub(c.caption, "%s+", " ")) else status_text()
			end,
			ref = text,
			id = "voice-dock-text",
			literal = true,
			shrink = 0,
			min_w = "100%",
			text_size = "$font.size.sm",
			color = function(): string
				return if call:get().role == "user" then "$text.secondary" else "$text.primary"
			end,
		},
	}
end

-- The small view, the island: a dot that moves with the call, what is being said, and the way to end it. Click it for the big view.
local function dock(look: { [string]: any }): Node
	local row: { [any]: any } = {
		id = "voice-dock",
		items = "center",
		gap = "$space.1",
		h = 30,
		pl = "$space.1",
		pointer_events = "auto",
		rounded = "$radius.full",
		origin = { 0, 0.5 },
		ui.row {
			id = "voice-dock-open",
			role = "button",
			label = locale.t("shell.voice.expand") :: any,
			items = "center",
			gap = "$space.1",
			min_w = 0,
			grow = 1,
			cursor = "pointer",
			on_click = function()
				expanded:set(true)
			end,
			Orb(22, "voice-dot"),
			said(),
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
	for k, v in look do
		row[k] = v
	end
	return ui.row(row)
end

-- The island in the free room of the sidebar's foot, between the voice button and what is at the right.
function M.Island(): Node
	local options = pop()
	options.w_full = true
	return ui.presence(function(): string?
		return if call:get().phase ~= "idle" and not is_big() and not no_foot() then "island" else nil
	end, function(): Node
		return dock { w_full = true, bg = "$hover" }
	end, options)
end

-- Over the window's lower left corner: the big view, and the island while the sidebar is away.
function M.Layer(): Node
	return ui.column {
		absolute = true,
		left = 12,
		bottom = function(): number
			return if no_foot() then 12 else 48
		end,
		pointer_events = "none",
		ui.presence(function(): string?
			if is_big() then
				return "card"
			end
			return if call:get().phase ~= "idle" and no_foot() then "island" else nil
		end, function(kind: string): Node
			if kind == "card" then
				return card()
			end
			return dock(floating { w = 200 })
		end, pop()),
	}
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
				expanded:set(false)
				ui.invoke("voice.start", {})
			else
				expanded:set(not expanded:peek())
			end
		end,
	}
end

return M
