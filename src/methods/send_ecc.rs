//! Sends an external contract call (ECC).
//!
//! Sends an external contract call to the RPC, returns the guaranteed execution status and the results the blockchain can provide at the moment.
//!
//! An external contract call carries no signer, public key, nonce or signature. The called contract accepts (and pays for) the call itself, by returning cleanly from its `__external_call` method.
//!
//! This code sample doesn't make any requests to the RPC node. It only shows how to construct the request.
//!
//! A full example on how to send an external contract call can be found at [`send_ecc`](https://github.com/near/near-jsonrpc-client-rs/blob/master/examples/send_ecc.rs).
//!
//! ## Example
//!
//! ```no_run
//! use near_jsonrpc_client::{methods, JsonRpcClient};
//! use near_primitives::transaction::EccTransaction;
//! use near_primitives::types::AccountId;
//! use near_primitives::views::TxExecutionStatus;
//! use serde_json::json;
//!
//! # #[tokio::main]
//! # async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
//! let client = JsonRpcClient::connect("https://archival-rpc.testnet.fastnear.com");
//!
//! let contract_id = "wallet.testnet".parse::<AccountId>()?;
//!
//! // The payload is opaque to the protocol, its format is up to the called contract.
//! let payload = json!({
//!     "receiver_id": "rpc_docs.testnet",
//!     "amount": "1000",
//! })
//! .to_string()
//! .into_bytes();
//!
//! let request = methods::send_ecc::RpcSendExternalCallRequest {
//!     external_call: EccTransaction::new(contract_id, payload),
//!     wait_until: TxExecutionStatus::IncludedFinal,
//! };
//! # Ok(())
//! # }
//! ```
use super::*;
pub use near_jsonrpc_primitives::types::transactions::{
    RpcSendExternalCallRequest, RpcTransactionResponse,
};

pub use near_jsonrpc_primitives::types::transactions::RpcTransactionError;

impl RpcMethod for RpcSendExternalCallRequest {
    type Response = RpcTransactionResponse;
    type Error = RpcTransactionError;

    fn method_name(&self) -> &str {
        "send_tx"
    }

    fn params(&self) -> Result<serde_json::Value, io::Error> {
        Ok(json!({
            "external_call_base64": common::serialize_ecc_transaction(&self.external_call)?,
            "wait_until": self.wait_until,
        }))
    }
}

impl private::Sealed for RpcSendExternalCallRequest {}
