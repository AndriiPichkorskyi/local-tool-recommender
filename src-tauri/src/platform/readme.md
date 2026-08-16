# Platform Adapters

This directory isolates operating-system-specific discovery and metadata collection behind shared backend interfaces.

## Files

- `mod.rs`: shared platform traits, types, and adapter selection.
- `macos.rs`: macOS application and system tool discovery.
- `macos_metadata.rs`: macOS metadata and local documentation source extraction.
- `macos_automator.rs`: macOS Automator action (`.action` bundle) discovery and localization.
- `linux.rs`: Linux desktop-entry application discovery.
- `windows.rs`: Windows registry-based application discovery.
