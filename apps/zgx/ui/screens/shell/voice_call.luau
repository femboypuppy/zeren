-- A voice call with Zeren: the button in the sidebar's foot, and the panel with the orb and what is being said. The call itself runs in the engine (a Codex voice session whose tools read and message your chats); src/voice_call.rs starts it and feeds this state.

local ds = require("@ds")
local locale = require("@ds/locale")

local M = {}

local call = ui.shared("voice_call", { phase = "idle", muted = false, caption = "", role = "", work = "idle", playing = false } :: any)
local levels = ui.shared("voice_call_levels", { mic = 0, speaker = 0 } :: any)
local open = ui.state("voice_call_open", false)

local ORB = 160

-- The call's state, for tests to stand in for the host that publishes it.
M.state = call

-- A soft orb that breathes, swells with your voice or the reply, and turns faster while the agents work.
local ORB_SHADER = ui.shader([[
fn fill(input: FillInput) -> vec4<f32> {
 let q = input.params[1];
 let p = (input.p - input.size * 0.5) / (input.size.x * 0.5);
 let r = length(p);
 let a = atan2(p.y, p.x);
 let t = input.time;
 let loud = max(q.x, q.y);
 let spin = 1.0 + 2.5 * step(0.5, q.z) * (1.0 - step(1.5, q.z));
 let radius = 0.5 + 0.03 * sin(t * 1.3) + 0.2 * loud;
 let ripple = (0.02 + 0.05 * loud) * sin(a * 3.0 + t * 1.7 * spin) + (0.015 + 0.03 * loud) * sin(a * 5.0 - t * 2.3 * spin);
 let d = r - (radius + ripple);
 let edge = clamp(0.5 - d * input.size.x * 0.5 * input.scale, 0.0, 1.0);
 let glow = exp(-max(d, 0.0) * 5.0) * (0.35 + 0.5 * loud);
 let hue = 0.5 + 0.5 * sin(a + t * 0.8 * spin);
 let warm = mix(input.params[0].rgb, input.params[2].rgb, hue);
 let light = clamp(1.0 - length(p - vec2(-0.25, -0.3)) * 1.3, 0.0, 1.0);
 let body = warm * (0.7 + 0.45 * light);
 return vec4(body, clamp(edge + glow * (1.0 - edge), 0.0, 1.0));
}
]], { fps = 60 })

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

local function Orb(): Node
	local el = ui.ref()
	ui.effect(function()
		local l: any, c: any = levels:get(), call:get()
		local node = el:get()
		if not node then
			return
		end
		local mode = if c.playing then 2 elseif c.work == "working" then 1 else 0
		local mic = if c.muted then 0 else l.mic
		anime.animate(node, { shaderParam4 = mic, shaderParam5 = l.speaker, shaderParam6 = mode, duration = 90, ease = "linear" })
	end)
	return ui.div {
		id = "voice-orb",
		role = "img",
		label = function(): string
			return locale.s(`shell.voice.state.{state_of(call:get())}`)
		end,
		w = ORB,
		h = ORB,
		shrink = 0,
		ref = el,
		bg_shader = ORB_SHADER,
		shader_clock = true,
		shader_params = { "$accent", { 0, 0, 0, 0 }, { 0.62, 0.45, 1, 1 }, { 0, 0, 0, 0 } },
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

local function body(): Node
	return ui.column {
		items = "center",
		gap = "$space.4",
		w_full = true,
		Orb(),
		ui.text {
			function(): string
				local c: any = call:get()
				return fail_text(c.error) or locale.s(`shell.voice.state.{state_of(c)}`)
			end,
			id = "voice-status",
			literal = true,
			weight = "$font.weight.medium",
			color = function(): string
				local c: any = call:get()
				return if fail_text(c.error) then "$danger" else "$text.primary"
			end,
		},
		ui.div {
			w_full = true,
			min_h = 56,
			items = "center",
			ui.text {
				function(): string
					local c: any = call:get()
					if c.caption ~= "" then
						return c.caption
					end
					return if c.phase == "live" then locale.s("shell.voice.hint") else ""
				end,
				id = "voice-caption",
				literal = true,
				wrap = true,
				align = "center",
				text_size = "$font.size.sm",
				color = function(): string
					local c: any = call:get()
					return if c.role == "user" then "$text.secondary" else "$text.tertiary"
				end,
			},
		},
		ui.show(function(): boolean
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
		}),
	}
end

local function hang_up()
	if call:peek().phase ~= "idle" then
		ui.invoke("voice.stop", {})
	end
end

-- The sidebar's foot: starts a call, or brings back the panel of the one going on.
M.Button = ui.component(function(): Node
	ui.effect(function()
		-- The panel closing (Escape, the button, a click outside) hangs up: no microphone stays open unseen.
		if not open:get() then
			hang_up()
		end
	end)
	ui.effect(function()
		-- A call that ended on its own (an error, the other side) leaves the panel open with the reason; ending it closes it.
		local c: any = call:get()
		if c.phase == "idle" and c.error == nil and open:peek() then
			open:set(false)
		end
	end)
	local dialog = ds.Dialog {
		open = open,
		size = "sm",
		title = locale.t("shell.voice.title") :: any,
		cancel = false,
		confirm = { label = locale.t("shell.voice.end") :: any },
		build = body,
	}
	return ui.div {
		shrink = 0,
		ds.IconButton {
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
					open:set(true)
					ui.invoke("voice.start", {})
				else
					open:set(true)
				end
			end,
		},
		dialog,
	}
end)

return M
