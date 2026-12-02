use near_jsonrpc_client::{JsonRpcClient, methods};
use near_jsonrpc_primitives::types::transactions::{
    RpcSendExternalCallRequest, RpcTransactionError, TimeoutErrorCause, TransactionInfo,
};
use near_primitives::transaction::EccTransaction;
use near_primitives::types::AccountId;
use near_primitives::views::TxExecutionStatus;
use tokio::time;

mod utils;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();

    let client = JsonRpcClient::connect("https://rpc.testnet.near.org");

    // An external contract call (ECC) carries no signer, public key, nonce or signature.
    // The contract accepts (and pays for) the call itself, by returning cleanly from its
    // `__external_call` method, so all we need is the contract and the payload to hand it.
    let contract_id: AccountId =
        utils::input("Enter the Account ID of the contract to call: ")?.parse()?;
    let payload = utils::input("Enter the payload to pass to the contract: ")?.into_bytes();
    let wait_until_str = utils::input(
        "Enter the desired guaranteed execution status (can be one of: NONE, INCLUDED, INCLUDED_FINAL, EXECUTED, FINAL): ",
    )?;
    let wait_until: TxExecutionStatus = serde_json::from_value(serde_json::json!(wait_until_str))?;

    let external_call = EccTransaction::new(contract_id.clone(), payload);

    let request = RpcSendExternalCallRequest {
        external_call,
        wait_until: wait_until.clone(),
    };

    let sent_at = time::Instant::now();
    let response = match client.call(request).await {
        Ok(response) => response,
        Err(err) => {
            // Unlike a signed transaction's hash, the id of an external call can't be computed
            // up front: it's derived from the height of the block that includes the call. So we
            // can only keep polling if the node has observed the call and told us its id.
            let tx_hash = match err.handler_error() {
                Some(RpcTransactionError::TimeoutError(Some(TimeoutErrorCause::Pending {
                    status,
                }))) => match status.final_execution_outcome.clone() {
                    Some(outcome) => outcome.into_outcome().transaction_outcome.id,
                    None => Err("timed out before the external call got an id")?,
                },
                Some(RpcTransactionError::TimeoutError(_)) => {
                    Err("timed out before the external call was observed on chain")?
                }
                _ => Err(err)?,
            };

            loop {
                let response = client
                    .call(methods::tx::RpcTransactionStatusRequest {
                        transaction_info: TransactionInfo::TransactionId {
                            tx_hash,
                            // There is no signer: the called contract stands in for it.
                            sender_account_id: contract_id.clone(),
                        },
                        wait_until: wait_until.clone(),
                    })
                    .await;
                let received_at = time::Instant::now();
                let delta = (received_at - sent_at).as_secs();

                if delta > 60 {
                    Err("time limit exceeded for the external call to be recognized")?;
                }

                match response {
                    Err(err) => match err.handler_error() {
                        Some(RpcTransactionError::TimeoutError(_)) => {}
                        _ => Err(err)?,
                    },
                    Ok(response) => {
                        break response;
                    }
                }
            }
        }
    };

    let received_at = time::Instant::now();
    let delta = (received_at - sent_at).as_secs();
    println!("response gotten after: {}s", delta);
    println!("response: {:#?}", response);

    Ok(())
}
