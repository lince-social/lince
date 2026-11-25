-- Prints mpv's own frame statistics when playback ends (the programs' harness).
local function dump()
    local keys = {"frame-drop-count", "decoder-frame-drop-count", "mistimed-frame-count", "vo-delayed-frame-count",
                  "vsync-jitter", "estimated-display-fps", "display-fps", "estimated-vf-fps", "video-sync"}
    local out = {}
    for _, k in ipairs(keys) do
        local v = mp.get_property_native(k)
        if v ~= nil then table.insert(out, string.format("%q:%s", k, type(v) == "string" and string.format("%q", v) or tostring(v))) end
    end
    io.stdout:write("MPVSTATS {" .. table.concat(out, ",") .. "}\n")
    io.stdout:flush()
end
mp.register_event("end-file", dump)
