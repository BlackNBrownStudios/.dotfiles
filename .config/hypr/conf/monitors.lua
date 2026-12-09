-- One rule for every output: its preferred mode, placed automatically.
-- scripts/display-mode.sh overrides this live for mirror and single-screen modes.
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })

-- The Sceptre sits left of the desk: matched by its description, so any port works.
hl.monitor({ output = "desc:Sceptre Tech Inc Sceptre J20", mode = "preferred", position = "auto-left", scale = 1 })
