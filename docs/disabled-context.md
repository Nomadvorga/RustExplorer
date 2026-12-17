# Disabled context commands

Context rows retain disabled commands supplied by the installed Shell handler.
`Row::disabled` defaults to `false`. `IExplorerCommand::GetState` with
`ECS_DISABLED` produces a visible, muted row; `ECS_HIDDEN` produces no row.
A failed state query also produces no row. Legacy `MFS_DISABLED` entries remain
visible in promoted menus, copied submenus, and the New menu. Existing command
discovery and promotion rules still decide which commands are shown.

The popup paints the title, hint, submenu arrow, selection mark, vector artwork,
and native icon in muted colors. Disabled entries cannot acquire pointer hover,
keyboard focus, a pressed state, a chosen ID, or an open submenu. Searches are
bounded even for empty menus and menus with every command disabled. Body indices
remain `0..strip`; action-strip indices remain `strip..items.len()`. Visual strip
placement continues to control Home/End and initial keyboard focus.

Dispatch retains the original Shell menu position, native command ID, or COM
object. Explorer commands recheck their own state and every parent command's
state immediately before invocation. The dynamic child-command path uses the
same filtering and bounded enumeration as the initial menu. Legacy dispatch
rechecks the current HMENU state and its ancestors. No command caption or
availability is synthesized to reproduce a particular installed product.

## Integration

The original implementation was based on v0.1.4.5 (`ba85a24`). It is integrated
with the asynchronous filesystem view, both native OLE source buttons and the
seven working Folder Options. The menu implementation lives in `src/popup.rs`,
`src/context.rs`, and `src/labels/icons.rs`; tests live beside the menu modules.
Both complete `Row` literals in `src/menus.rs` include the new field. The original
two-line caller patch is retained as historical integration material and is not
applied by the current validation runner.

## Validation

Run from the integrated checkout, using a fresh output directory:

```powershell
./tools/disabled-context-check.ps1 -Output C:/path/to/fresh-validation
```

The checker builds the current checkout with the locked dependencies and release
profile in `%LOCALAPPDATA%/Temp/opencode/disabled-context-current-target` (or an
explicit `-TargetDirectory`). It records the source, application and test hashes.
An isolated OptionsTests record supplies a known baseline and is removed after
the run; production application settings and Explorer preferences are unchanged.
It runs the ordinary unit suite and the explicitly ignored popup/COM tests on an
owned `RustParity...` desktop through `tools/ui-isolated.ps1`. The new tests refuse
the main desktop.
The subsequent application regression also refuses the main desktop and sends
window messages only to that desktop. It creates and cleans its own unique
fixture, exercises actual image rotation and Windows compression, and records
screenshots and command identities.

The focused tests cover all 64 disabled masks for three body and three strip
commands in both placements, Home/End/arrows/Tab/activation, empty and all-disabled
menus, pagination, real mouse messages, submenu focus, stale chosen indices,
muted rendering in both themes, fake Explorer COM enumeration and stale state,
legacy HMENU state and original numeric dispatch offsets. The installed-command
probe records current Explorer and legacy states without invoking those commands.

The combined release build passed **84 ordinary tests**, **seven explicitly run
popup tests**, and **six explicitly run COM/legacy tests**: **97 executed, zero
failures**. Five pre-existing provider/benchmark/native-dialog checks remain
separate; the thirteen desktop-dependent additions were all run explicitly.
The application regression passed **13 checks**, including actual rotation of an
owned PNG and creation of a Windows ZIP containing the selected `Note.txt`.
Evidence is under
`C:\Users\PC\RustExplorer-References\parity-20261217\disabled-context-combined`.
The current-source checker, source/test/application hashes, hidden desktop names,
installed-command inventory, both theme captures and operation traces are saved
there. The two existing asynchronous-geometry diagnostic warnings remain.

The final v0.1.5 build repeated the same **97 tests and 13 application checks**
from the primary checkout. Its source and binary identities, operation evidence
and both theme captures are recorded separately under
`C:\Users\PC\RustExplorer-References\parity-20261217\release-0.1.5-disabled-final`.
The ordinary invocation reports 84 passed and 18 ignored; explicitly running
all thirteen new desktop-dependent tests leaves five pre-existing checks outside
this run. [Release protocol](release-0.1.5.md) records the final EXE identity.
The same final executable passed 245 further GUI assertions and 43 physical OLE
assertions, including both source buttons and bidirectional Explorer transfers.
Together with the thirteen application context checks, all 301 assertions passed.
The release summary audits the nine CSV files and final executable hash.

The current installed-command probe does not expose the disabled AI command seen
in the earlier native Explorer corpus. The existing discovery paths return
enabled roots and a hidden registration on this machine's isolated desktop.
Disabled behavior is therefore validated with controlled COM/HMENU handlers and
real popup windows; the installed AI command itself is not claimed as verified.
The feature does not expand Shell command discovery.
