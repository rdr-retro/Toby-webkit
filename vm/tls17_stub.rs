//! TLS sobre Windows: sin libc/poll/socketpair aquí se usa el socket del host
//! cuando esté disponible; mientras tanto se desactiva el handshake nativo y el
//! llamador cae al error de la conexión, con el mismo tipo que Linux.
//! `TlsInfo` se mantiene para que la estructura del VM no cambie.

use crate::{Outcome, Vm, VmError};

#[derive(Clone, Debug, Default)]
pub(crate) struct TlsInfo {
    pub(crate) protocol: String,
    pub(crate) cipher: String,
    pub(crate) alpn: String,
    pub(crate) chain: Vec<Vec<u8>>,
}

impl Vm {
    /// En Windows no hay handshake TLS propio en esta compilación.
    pub(crate) fn register_tls17(&mut self) {}

    /// Sin TLS nativo: no se intercepta nada y la llamada sigue su curso normal.
    pub(crate) fn tls17_call(
        &mut self,
        _declaring: &str,
        _args: &[u32],
        _sig: &str,
        _name: &str,
    ) -> Option<Result<Outcome, VmError>> {
        None
    }
}