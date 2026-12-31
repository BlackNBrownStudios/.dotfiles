-- Stacks (Hyprland groups) on a workspace.
local M = {}

local function open_stack(w) return w and w.group and not w.group.locked and not w.group.denied end

-- join(w): put w in a tiled stack already on its workspace. Returns whether it is in one.
function M.join(w)
    for _, other in ipairs(hl.get_windows({ workspace = w.workspace.addressable_name, floating = false })) do
        if other.address ~= w.address and open_stack(other) then
            other.group:add(w)
            return true
        end
    end
    return w.group ~= nil
end

-- peers(w): the addresses of the other windows in w's stack.
function M.peers(w)
    local found = {}
    for _, other in ipairs(w.group and hl.get_windows() or {}) do
        if other.address ~= w.address and other.group == w.group then found[#found + 1] = other.address end
    end
    return found
end

-- rejoin(w, peers): put w back in the stack that holds the first of peers still in one there.
function M.rejoin(w, peers)
    for address in peers:gmatch("0x%x+") do
        local peer = hl.get_window("address:" .. address)
        if open_stack(peer) and peer.workspace.addressable_name == w.workspace.addressable_name then
            peer.group:add(w)
            return true
        end
    end
    return false
end

return M
