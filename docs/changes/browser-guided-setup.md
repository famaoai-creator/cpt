# Resume Browser Bridge setup from the terminal

Previously a shell pointing at a second configuration could suggest removing a working
host. Connecting the browser and reviewing the pending settings required separate steps.

Run `cpt-browser onboard` from the managed tree. It checks the current installation,
offers the home environment when its host matches, skips completed steps and checks
connectivity again after review. Acceptance covers **all** pending operator changes.
The person can decline, inspect the files and rerun the command. A different fingerprint
requires a fresh review. No site operation or payment is submitted.

Update cpt-browser alongside cpt. Existing profiles and manual commands remain valid.
For discovery, add the browser project to the shelf and reinstall tax-payment v3 if
using the kit. See [Browser Bridge](../../projects/browser/README.md) for setup and recovery.

Standalone builds now keep the workspace manifest key order so switching builds does not cause a false update prompt. Older sorted manifests can be refreshed once with `cpt-browser repair`.
