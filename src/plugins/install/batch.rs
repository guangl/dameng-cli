use anyhow::Result;

use super::program::require_executable;
use super::publish::StagedInstall;
use crate::catalog::{Catalog, Change, Installed};
use crate::plugins::hooks;
use crate::runtime::{blocking, config::Config};

#[derive(Default)]
pub struct InstallBatch {
    installs: Vec<StagedInstall>,
    retained: Vec<(Installed, Option<String>)>,
}

impl InstallBatch {
    pub fn push(&mut self, item: StagedInstall) {
        self.installs.push(item);
    }

    pub fn retain(&mut self, old: Installed, rename: Option<String>) {
        self.retained.push((old, rename));
    }

    fn changes(&self) -> impl Iterator<Item = Change<'_>> {
        let installs = self
            .installs
            .iter()
            .map(|item| Change::install(&item.installed.info, item.old.as_ref()));
        let retained = self
            .retained
            .iter()
            .map(|(old, rename)| Change::retain(old, rename.as_deref()));
        installs.chain(retained)
    }

    fn renames(&self) -> impl Iterator<Item = (&Installed, &str)> {
        self.retained
            .iter()
            .filter_map(|(old, name)| name.as_deref().map(|name| (old, name)))
    }

    fn validate(&self, db: &Catalog, config: &Config) -> Result<()> {
        db.check_changes(self.changes())?;
        for (old, _) in &self.retained {
            require_executable(&config.plugins.join(&old.executable), &old.info.id)?;
        }
        for item in &self.installs {
            require_executable(&item.path, &item.installed.info.id)?;
        }
        Ok(())
    }

    fn write(mut self, config: &Config) -> Result<Self> {
        let db = Catalog::open(&config.data)?;
        db.transaction(|db| {
            // Hooks can change other plugins, including entries we were going to skip.
            self.validate(db, config)?;
            for (old, alias) in self.renames() {
                db.set_alias(&old.info.id, Some(alias))?;
            }
            for item in &mut self.installs {
                item.write(db)?;
            }
            Ok(())
        })?;
        for item in &mut self.installs {
            item.activate(config);
        }
        Ok(self)
    }

    pub async fn commit(self, config: &Config) -> Result<()> {
        if self.installs.is_empty() && self.renames().next().is_none() {
            return self.validate(&Catalog::read(&config.data)?, config);
        }
        // Hooks must not remove or rename plugins retained by this restore.
        let affected = self
            .installs
            .iter()
            .map(|i| &i.installed.info.id)
            .chain(self.retained.iter().map(|(old, _)| &old.info.id));
        let _locks = affected
            .map(|id| hooks::lock(&config.data, id))
            .collect::<Result<Vec<_>>>()?;
        // Fail before running any hook. Never hold a catalog lock while running plugin code.
        if self.installs.iter().any(StagedInstall::has_pre_hook) {
            self.validate(&Catalog::read(&config.data)?, config)?;
            for item in &self.installs {
                item.hook(config, item.pre_hook()).await?;
            }
        }
        let settings = config.clone();
        let batch = blocking(move || self.write(&settings)).await?;
        // Every install is now active. Run every post hook and return the first error.
        let mut result = Ok(());
        for item in batch.installs {
            result = result.and(item.post_hook(config).await);
        }
        result
    }
}
