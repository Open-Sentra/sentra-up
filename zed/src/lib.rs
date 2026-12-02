use zed_extension_api as zed;

struct SentraUp;

impl zed::Extension for SentraUp {
    fn new() -> Self {
        Self
    }

    fn context_server_command(
        &mut self,
        _context_server_id: &zed::ContextServerId,
        _project: &zed::Project,
    ) -> zed::Result<zed::Command> {
        if zed::current_platform().0 != zed::Os::Linux {
            return Err("Sentra Up requires a Linux workspace host.".into());
        }
        Ok(zed::Command {
            command: "/usr/local/bin/sentra-up".into(),
            args: vec!["zed-mcp".into()],
            env: vec![],
        })
    }
}

zed::register_extension!(SentraUp);
