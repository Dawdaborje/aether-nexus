# Aether Nexus documentation

Aether Nexus is the native client project for Aether. People see it as **MyAether** on every platform; Nexus is the internal code name (see [Naming](design/desktop-mobile-clients.md#naming)). These documents describe the client architecture and the coordinated work required in the Aether server.

- [Roadmap](roadmap.md): what is built, what comes next, and how it lines up with Aether's releases.
- [Desktop and mobile clients](design/desktop-mobile-clients.md): naming, goals, plugin page declarations, offline behavior, and the Aether implementation plan.
- [Architecture](design/architecture.md): crate layout, client runtime, onboarding and enrollment, page model, pages derived from web pages, device actions, protocol, workspace-grouped catalog, local data, failure behavior, testing, performance targets, delivery order and decision gates.
- [Responsive pages and themes](design/responsive-and-themes.md): size classes, one adaptive page for phone, tablet and desktop, the `nexus` section of a theme plugin, and the related security rules (`NXS-SEC-73` to `77`).
- [First run, sign-up and custom builds](design/first-run-and-sign-up.md): the welcome screen, what new people choose, sign-up in both Aether editions, and the setup file for building your own version.
- [Security](design/security.md): threat model, authentication and device model, authorization, transport, local data protection, numbered requirements (`NXS-SEC-nn`) and the verification checklist.

The backend changes listed in the design documents are requirements for the Aether repository. Part of them is built; the roadmap says which.
