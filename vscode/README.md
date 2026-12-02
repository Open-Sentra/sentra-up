# Sentra Up for Visual Studio Code

Open a Sentra engine repository, the sentra-up repository, or their parent folder. In a trusted Linux workspace, choose **Sentra Up** in the Activity Bar. Remote SSH users should install the extension and the controller on the Linux workspace host.

Select an engine to prepare a package from a release or source. Review its installation plan, verify the package and select **Install Package** when ready. Start or stop each engine from its menu. **Recent Operations** shows activity on this host.

If the controller is missing, use **Installation Guide**, install it on the workspace host and select **Retry**. The extension runs as the current user. Administrator credentials are requested by the operating system in a terminal.

[Installation and operator guide](https://github.com/Open-Sentra/sentra-up#vs-code)

Select **Prepare and Start All** in the Engines view to configure a shared host. The integrated task terminal shows package and network discovery, Manager and SOCB choices, the approval prompt and per-engine readiness.

Use the Engines view menu to preview changes, run health checks or start a saved release set. The Packages menu exports the last verified set, creates an offline kit and installs a kit after checking its SHA-256. In Recent Operations, right-click an operation and choose **Show Service Logs for Operation** to read the matching system journal interval.
