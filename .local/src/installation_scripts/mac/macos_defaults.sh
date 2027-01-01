#!/usr/bin/env bash

# macOS System Defaults Configuration
# Run this to set sensible macOS defaults for development

set -e

# --- Privilege gate -----------------------------------------------------------
# Every step in this script that needs a root password goes through priv().
# When NO_SUDO=1 (set by `install.sh --no-sudo`, or exported directly), those
# steps are skipped instead of prompting for a password — so the whole install
# runs unattended on a stock laptop. The skipped steps are headless/server-mode
# tweaks (disable sleep, disable FileVault, enable auto-login); everything that
# does NOT need root (Dock/Finder/keyboard/trackpad defaults) still applies.
NO_SUDO="${NO_SUDO:-0}"

priv() {
    if [[ "$NO_SUDO" == "1" ]]; then
        echo "  - [no-sudo] skipping privileged step: $*"
        return 0
    fi
    sudo "$@"
}

echo "Configuring macOS defaults..."
[[ "$NO_SUDO" == "1" ]] && echo "  - NO_SUDO=1: privileged steps (sleep/FileVault/auto-login) will be skipped"

# Close System Preferences to prevent conflicts
osascript -e 'tell application "System Preferences" to quit' 2>/dev/null || true
osascript -e 'tell application "System Settings" to quit' 2>/dev/null || true

###############################################################################
# Keyboard                                                                     #
###############################################################################

# Disable press-and-hold for keys in favor of key repeat
defaults write NSGlobalDomain ApplePressAndHoldEnabled -bool false

# Fast key repeat rate (lower = faster)
defaults write NSGlobalDomain KeyRepeat -int 2
defaults write NSGlobalDomain InitialKeyRepeat -int 15

# Disable automatic capitalization
defaults write NSGlobalDomain NSAutomaticCapitalizationEnabled -bool false

# Disable smart dashes
defaults write NSGlobalDomain NSAutomaticDashSubstitutionEnabled -bool false

# Disable automatic period substitution
defaults write NSGlobalDomain NSAutomaticPeriodSubstitutionEnabled -bool false

# Disable smart quotes
defaults write NSGlobalDomain NSAutomaticQuoteSubstitutionEnabled -bool false

# Disable auto-correct
defaults write NSGlobalDomain NSAutomaticSpellingCorrectionEnabled -bool false

###############################################################################
# Spotlight (disable default shortcut to avoid conflicts)                     #
###############################################################################

# Disable Spotlight keyboard shortcut (Cmd+Space) to free it up
# Raycast uses its own hotkey (Cmd+D by default) - this doesn't affect Raycast
defaults write com.apple.symbolichotkeys AppleSymbolicHotKeys -dict-add 64 "<dict><key>enabled</key><false/><key>value</key><dict><key>parameters</key><array><integer>65535</integer><integer>49</integer><integer>1048576</integer></array><key>type</key><string>standard</string></dict></dict>"

echo "  - Spotlight Cmd+Space shortcut disabled (Raycast unaffected)"

###############################################################################
# Finder                                                                       #
###############################################################################

# Show hidden files
defaults write com.apple.finder AppleShowAllFiles -bool true

# Show all filename extensions
defaults write NSGlobalDomain AppleShowAllExtensions -bool true

# Show status bar
defaults write com.apple.finder ShowStatusBar -bool true

# Show path bar
defaults write com.apple.finder ShowPathbar -bool true

# Keep folders on top when sorting by name
defaults write com.apple.finder _FXSortFoldersFirst -bool true

# When performing a search, search the current folder by default
defaults write com.apple.finder FXDefaultSearchScope -string "SCcf"

# Disable warning when changing file extension
defaults write com.apple.finder FXEnableExtensionChangeWarning -bool false

# Avoid creating .DS_Store files on network or USB volumes
defaults write com.apple.desktopservices DSDontWriteNetworkStores -bool true
defaults write com.apple.desktopservices DSDontWriteUSBStores -bool true

# Use list view in all Finder windows by default
defaults write com.apple.finder FXPreferredViewStyle -string "Nlsv"

###############################################################################
# Menu Bar                                                                     #
###############################################################################

# Auto-hide menu bar always (not just in full screen)
defaults write NSGlobalDomain _HIHideMenuBar -bool true

echo "  - Menu bar set to always auto-hide"

###############################################################################
# App Shortcuts — disable Cmd+M (Minimize)                                    #
###############################################################################

# Map both spellings to an obscure combo so Cmd+M stops stealing focus.
# AeroSpace uses Cmd+M; this prevents macOS from intercepting it.
defaults write NSGlobalDomain NSUserKeyEquivalents -dict-add "Minimize"  "@~^\\U00a7"
defaults write NSGlobalDomain NSUserKeyEquivalents -dict-add "Minimise"  "@~^\\U00a7"

echo "  - Cmd+M (Minimize/Minimise) remapped to an unused combo"

###############################################################################
# Dock                                                                         #
###############################################################################

# Set dock icon size
defaults write com.apple.dock tilesize -int 48

# Minimize windows into their application icon
defaults write com.apple.dock minimize-to-application -bool true

# Don't show recent applications in Dock
defaults write com.apple.dock show-recents -bool false

# Auto-hide the Dock
defaults write com.apple.dock autohide -bool true

# Remove the auto-hiding Dock delay
defaults write com.apple.dock autohide-delay -float 0

# Speed up animation when hiding/showing the Dock
defaults write com.apple.dock autohide-time-modifier -float 0.3

###############################################################################
# Screenshots                                                                  #
###############################################################################

# Save screenshots to Downloads
defaults write com.apple.screencapture location -string "${HOME}/Downloads"

# Save screenshots in PNG format (other options: BMP, GIF, JPG, PDF, TIFF)
defaults write com.apple.screencapture type -string "png"

# Disable shadow in screenshots
defaults write com.apple.screencapture disable-shadow -bool true

# Set F7 as shortcut for "Copy picture of selected area to clipboard"
# Symbolic hotkey 31 = screenshot area to clipboard, keycode 98 = F7, modifiers 0 = none
# First param must be 65535 (no Unicode char) for function keys — not the keycode
defaults write com.apple.symbolichotkeys AppleSymbolicHotKeys -dict-add 31 "<dict><key>enabled</key><true/><key>value</key><dict><key>parameters</key><array><integer>65535</integer><integer>98</integer><integer>0</integer></array><key>type</key><string>standard</string></dict></dict>"

echo "  - Screenshot area to clipboard set to F7"

###############################################################################
# Trackpad & Mouse                                                            #
###############################################################################

# Trackpad: enable tap to click
defaults write com.apple.driver.AppleBluetoothMultitouch.trackpad Clicking -bool true
defaults -currentHost write NSGlobalDomain com.apple.mouse.tapBehavior -int 1
defaults write NSGlobalDomain com.apple.mouse.tapBehavior -int 1

# Trackpad: enable three finger drag
defaults write com.apple.AppleMultitouchTrackpad TrackpadThreeFingerDrag -bool true
defaults write com.apple.driver.AppleBluetoothMultitouch.trackpad TrackpadThreeFingerDrag -bool true

# Increase trackpad tracking speed (0-3, 3 is fastest)
defaults write NSGlobalDomain com.apple.trackpad.scaling -float 2.5

###############################################################################
# Energy & Performance                                                         #
###############################################################################

# Prevent system sleep entirely (all power sources)
priv pmset -a sleep 0 2>/dev/null || true

# Prevent display sleep (all power sources)
priv pmset -a displaysleep 0 2>/dev/null || true

# Disable idle sleep (prevents sleep even with no user activity)
priv pmset -a disablesleep 1 2>/dev/null || true

# Disable hibernation (speeds up wake if sleep somehow triggers)
priv pmset -a hibernatemode 0 2>/dev/null || true

# Prevent hard drive sleep
priv pmset -a disksleep 0 2>/dev/null || true

if [[ "$NO_SUDO" == "1" ]]; then
    echo "  - Sleep settings skipped (no-sudo)"
else
    echo "  - Sleep fully disabled (all power sources)"
fi

###############################################################################
# Auto-Login                                                                   #
###############################################################################

# Disable FileVault (full-disk encryption) if enabled
# FileVault blocks auto-login and unattended restarts, making it incompatible
# with headless/server use. Safe to disable for home LAN machines.
if [[ "$NO_SUDO" == "1" ]]; then
    echo "  - [no-sudo] skipping FileVault disable (run manually if needed: sudo fdesetup disable)"
elif fdesetup status 2>/dev/null | grep -q "On"; then
    echo "  - FileVault is enabled, disabling..."
    priv fdesetup disable 2>/dev/null || echo "  - WARNING: Failed to disable FileVault (may need manual intervention)"
else
    echo "  - FileVault already disabled"
fi

# Enable automatic login for the current user
CURRENT_USER=$(whoami)
priv defaults write /Library/Preferences/com.apple.loginwindow autoLoginUser -string "$CURRENT_USER" 2>/dev/null || true

if [[ "$NO_SUDO" == "1" ]]; then
    echo "  - Auto-login skipped (no-sudo)"
else
    echo "  - Auto-login configured for $CURRENT_USER (takes effect after restart)"
fi

###############################################################################
# Security                                                                     #
###############################################################################

# Require password immediately after sleep or screen saver begins
defaults write com.apple.screensaver askForPassword -int 1
defaults write com.apple.screensaver askForPasswordDelay -int 0

###############################################################################
# Terminal & Development                                                       #
###############################################################################

# Only use UTF-8 in Terminal.app
defaults write com.apple.terminal StringEncodings -array 4

# Enable Secure Keyboard Entry in Terminal.app
defaults write com.apple.terminal SecureKeyboardEntry -bool true

###############################################################################
# Activity Monitor                                                             #
###############################################################################

# Show the main window when launching Activity Monitor
defaults write com.apple.ActivityMonitor OpenMainWindow -bool true

# Show all processes in Activity Monitor
defaults write com.apple.ActivityMonitor ShowCategory -int 0

# Sort Activity Monitor results by CPU usage
defaults write com.apple.ActivityMonitor SortColumn -string "CPUUsage"
defaults write com.apple.ActivityMonitor SortDirection -int 0

###############################################################################
# Activate changes                                                             #
###############################################################################

echo "Activating changes..."

# Flush preferences cache — required for NSUserKeyEquivalents and symbolichotkeys
# to take effect without a full logout/login
killall cfprefsd &>/dev/null || true

# Activate symbolic hotkeys (Spotlight disable, F7 screenshot) immediately
/System/Library/PrivateFrameworks/SystemAdministration.framework/Resources/activateSettings -u 2>/dev/null || true

for app in "Dock" "Finder" "SystemUIServer"; do
    killall "${app}" &>/dev/null || true
done

echo ""
echo "macOS defaults configured!"
echo ""
echo "NOTE: Log out and back in for all changes to take effect"
echo ""
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
