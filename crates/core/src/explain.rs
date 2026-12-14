use querytap_explain::Target;
use querytap_proxy::Upstream;
use querytap_store::ListenerDef;

use crate::listeners::tls_config;

/// Where to run `EXPLAIN` for a listener: its upstream, with the listener's TLS settings.
pub fn target(
    def: ListenerDef,
    user: String,
    database: String,
    password: String,
) -> Result<Target, String> {
    let tls = Upstream::new(&def.upstream_host, &tls_config(&def)?).map_err(|e| e.to_string())?;
    Ok(Target {
        host: def.upstream_host,
        port: def.upstream_port,
        user,
        database,
        password,
        tls,
    })
}
