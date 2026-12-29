# MiniBook Toolkit 0.17.3

This update addresses a freeze and subsequent crash seen on a MiniBook X after a graphics driver restart. Toolkit now closes before switching refresh rates and reopens when the operation finishes. A separate Windows dialog handles the 15-second confirmation, even while the main interface is closed.

- **Already using the Toolkit profile?** Update in place. The app now recognizes the factory 50/60 Hz timing pair even when Windows has refreshed its cached panel data. You do not need to reinstall a recognized profile.
- **Trying 60 Hz?** Use only the built-in panel. If you see stripes or flicker, choose **Revert to 50 Hz**. With no response, the guard attempts to restore 50 Hz. **After reboots too** enables restoration at Toolkit startup, not a firmware change.
- **Going back to stock?** Select **Return to stock 50 Hz**, then remove the profile before uninstalling. The display profile is experimental and survives app removal.

## Windows installer

`minibook-toolkit-0.17.3-setup.exe` (4,283,562 bytes)

SHA-256: `9919C298A110D0842A847C5CA2E73E4453D9B3DB3A8C3E54E7885F7055417772`
