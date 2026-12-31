-- Stacks (Hyprland groups) on a workspace.
local M = {}

-- join(w): put w in a tiled stack already on its workspace. Returns whether it is in one.
function M.join(w)
    for _, other in ipairs(hl.get_windows({ workspace = w.workspace.addressable_name, floating = false })) do
        local g = other.group
        if other.address ~= w.address and g and not g.locked and not g.denied then
            g:add(w)
            return true
        end
    end
    return w.group ~= nil
end

return M
