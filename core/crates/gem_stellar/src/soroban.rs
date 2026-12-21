use primitives::{SignerError, TransactionLoadInput};
use stellar_xdr::curr::{HostFunction, Limits, OperationBody, ReadXdr, ScAddress, SorobanAuthorizedFunction, SorobanCredentials, Transaction, TransactionEnvelope, TransactionExt};

pub fn invocation(input: &TransactionLoadInput) -> Result<Transaction, SignerError> {
    let extra = input.input_type.get_generic_data().map_err(SignerError::invalid_input)?;
    let encoded = extra.data_as_str().map_err(SignerError::invalid_input)?;
    let TransactionEnvelope::Tx(envelope) = TransactionEnvelope::from_xdr_base64(encoded, Limits { depth: 32, len: 32768 }).map_err(SignerError::from_display)? else {
        return SignerError::invalid_input_err("Expected a v1 envelope");
    };
    let tx = envelope.tx;
    if !envelope.signatures.is_empty()
        || tx.source_account.to_string() != input.sender_address
        || tx.seq_num.0 <= 0
        || tx.seq_num.0 as u64 != input.metadata.get_sequence()?
        || !matches!(tx.ext, TransactionExt::V1(_))
        || tx.operations.len() != 1
        || tx.operations[0].source_account.is_some()
        || tx.fee == 0
    {
        return SignerError::invalid_input_err("Expected one unsigned Soroban operation with current sender and sequence");
    }
    let OperationBody::InvokeHostFunction(op) = &tx.operations[0].body else {
        return SignerError::invalid_input_err("Expected host function");
    };
    let HostFunction::InvokeContract(call) = &op.host_function else {
        return SignerError::invalid_input_err("Expected contract invocation");
    };
    if !matches!(&call.contract_address,ScAddress::Contract(id) if id.to_string()==extra.to && extra.to==input.destination_address)
        || op
            .auth
            .iter()
            .any(|auth| auth.credentials != SorobanCredentials::SourceAccount || !auth.root_invocation.sub_invocations.is_empty() || !matches!(&auth.root_invocation.function,SorobanAuthorizedFunction::ContractFn(f) if f==call))
    {
        return SignerError::invalid_input_err("Unexpected Soroban target or authorization");
    }
    Ok(tx)
}
