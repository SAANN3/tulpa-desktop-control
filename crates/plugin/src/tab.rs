use serde_json::Value;
use tulpa_plugin::{Block, Failure, Section, Tab};

use super::Computer;

impl Computer {
    pub(super) async fn computer_tab(&self, user: i64) -> Tab {
        let mask = self.permissions.mask(user).await;
        let mut permissions = Section::new("Permissions")
            .block(Block::hint("These switches restrict your own account only. Everything is open by default."));
        for (key, label, on) in [
            ("tree", "List windows and inspect controls", mask.tree),
            ("shot", "Take screenshots", mask.shot),
            ("mouse", "Move the pointer and click", mask.mouse),
            ("keyboard", "Type and press keys", mask.keyboard),
        ] {
            permissions = permissions.block(Block::switch(key, label, on));
        }
        Tab::new()
            .section(Section::new("Desktop")
                .block(Block::hint("Desktop control is open to every Tulpa user while the plugin is enabled.")))
            .section(permissions)
    }

    pub(super) async fn update_tab(&self, user: i64, action: &str, args: Value) -> Result<Tab, Failure> {
        let on = args["on"].as_bool().ok_or_else(|| Failure::bad_args("the switch sent no value"))?;
        self.permissions.set(user, action, on).await?;
        Ok(self.computer_tab(user).await)
    }
}