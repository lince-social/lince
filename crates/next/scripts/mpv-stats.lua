-- mpv's own frame statistics for the programs' harness (programs.sh), printed while the video still
-- plays: one MPVSTATS-START line `from` seconds after the file loaded (the warm-up's counts, to
-- subtract) and one MPVSTATS line at `at` seconds (`--script-opts=mpvstats-at=29,mpvstats-from=3`;
-- `at` defaults to 1 s before a 30 s `--length`). Not at end-file: once `--length` has ended
-- playback the video output is gone and only display-fps is left (round 5's runs; the
-- Compositor's crates/compositor/scripts/mpv-stats.lua dumps there). If playback ends before the
-- timer, the line is printed at end-file with what is left, marked so.
local opts = { at = 29, from = 3 }
require("mp.options").read_options(opts, "mpvstats")

local keys = {"frame-drop-count", "decoder-frame-drop-count", "mistimed-frame-count", "vo-delayed-frame-count",
              "vsync-jitter", "estimated-display-fps", "display-fps", "estimated-vf-fps", "container-fps",
              "video-sync", "playback-time", "estimated-frame-number", "hwdec-current", "current-vo"}

local function dump(tag, when)
    local out = { string.format("%q:%q", "when", when) }
    for _, k in ipairs(keys) do
        local v = mp.get_property_native(k)
        if v ~= nil then
            table.insert(out, string.format("%q:%s", k, type(v) == "string" and string.format("%q", v) or tostring(v)))
        end
    end
    io.stdout:write(tag .. " {" .. table.concat(out, ",") .. "}\n")
    io.stdout:flush()
end

local printed = false
mp.register_event("file-loaded", function()
    if opts.from > 0 and opts.from < opts.at then
        mp.add_timeout(opts.from, function() dump("MPVSTATS-START", "timer") end)
    end
    mp.add_timeout(opts.at, function()
        if not printed then
            printed = true
            dump("MPVSTATS", "timer")
        end
    end)
end)
mp.register_event("end-file", function()
    if not printed then
        printed = true
        dump("MPVSTATS", "end-file")
    end
end)
