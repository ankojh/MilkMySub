//! What the user decided in setup.
use super::*;

/// The CLI that the user chose for a provider.
#[derive(Clone, Debug, PartialEq)]
pub struct Chosen {
    pub path: String,
    /// The resolved file, when the user had to confirm it.
    pub confirmed: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decided {
    pub provider: ProviderId,
    /// None until the provider was read or disconnected.
    pub connected: Option<bool>,
    pub chosen: Option<Chosen>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setup {
    pub finished: bool,
    pub connections: Vec<Decided>,
}

impl Store {
    pub fn setup(&self) -> Result<Setup> {
        check_version(&self.0)?;
        let finished = "SELECT setup_finished FROM preferences WHERE singleton=1";
        let finished = self.0.query_row(finished, [], |r| r.get(0))?;
        let mut query = self.0.prepare(
            "SELECT provider,connected,path,confirmed FROM connections ORDER BY provider",
        )?;
        let rows = query.query_map([], |r| {
            let path: Option<String> = r.get(2)?;
            let confirmed = r.get(3)?;
            let chosen = path.map(|path| Chosen { path, confirmed });
            Ok((r.get(0)?, r.get(1)?, chosen))
        })?;
        let connections = rows.map(|row| {
            let (provider, connected, chosen) = row?;
            Ok(Decided {
                provider: decode(provider)?,
                connected,
                chosen,
            })
        });
        Ok(Setup {
            finished,
            connections: connections.collect::<Result<_>>()?,
        })
    }

    pub fn finish_setup(&mut self) -> Result<()> {
        let tx = self.write()?;
        tx.execute("UPDATE preferences SET setup_finished=1", [])?;
        Ok(tx.commit()?)
    }

    pub fn save_connected(&mut self, provider: ProviderId, connected: bool) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO connections(provider,connected) VALUES(?,?)
             ON CONFLICT(provider) DO UPDATE SET connected=excluded.connected",
            params![encode(&provider)?, connected],
        )?;
        if !connected {
            queue::revoke(&tx, &encode(&provider)?)?;
        }
        Ok(tx.commit()?)
    }

    pub fn save_chosen(&mut self, provider: ProviderId, chosen: &Chosen) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO connections(provider,path,confirmed) VALUES(?,?,?)
             ON CONFLICT(provider) DO UPDATE SET path=excluded.path,confirmed=excluded.confirmed",
            params![encode(&provider)?, chosen.path, chosen.confirmed],
        )?;
        queue::revoke(&tx, &encode(&provider)?)?;
        Ok(tx.commit()?)
    }
}
