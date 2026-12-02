# Sentra Up for Zed

This extension exposes four read-only tools in Zed's Agent panel: service state, operation history, prepared packages and engine plans. It starts the Linux controller at `/usr/local/bin/sentra-up zed-mcp`; install a controller built from this source before loading the extension.

In Zed, choose **Extensions → Install Dev Extension** and select this directory. For interactive operator commands, use the project tasks in the repository's `.zed/tasks.json` through **task: spawn**. The [main guide](https://github.com/Open-Sentra/sentra-up#zed) explains how to copy those tasks into another worktree.

The current Zed extension API does not provide custom sidebar views or editor command registrations like VS Code. The Agent tools cannot install, start or stop services. Those actions remain in the terminal, where the existing Sentra Up prompts and authorization flow are visible.
