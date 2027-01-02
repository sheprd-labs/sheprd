#[derive(Debug, thiserror::Error)]
pub enum Error {
    // keep-sorted start
    #[error("Provider operation cancelled")]
    Cancelled,
    #[error("Provider helper is unavailable or incompatible. Update sheprd-acp.")]
    Incompatible,
    #[error("Cannot communicate with the provider helper")]
    Io(#[from] std::io::Error),
    #[error("Provider settings exceed the size limit")]
    Limit,
    #[error("{message}")]
    Operation { code: String, message: String },
    #[error("This action is unavailable on a remote provider host")]
    RemoteDenied,
    #[error(
        "The remote provider helper did not confirm this profile. Update sheprd-acp on the host."
    )]
    RemoteHandshake,
    #[error("Could not verify the SSH host. Check its saved host key and connection settings.")]
    Ssh(#[source] Box<crate::Error>),
    #[error("Provider helper timed out")]
    Timeout,
    #[error("The approved SSH destination is unavailable or changed. Verify it and approve again.")]
    UntrustedHost,
    // keep-sorted end
}
