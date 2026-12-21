use bitcoin::{
    ScriptBuf,
    blockdata::{opcodes::all::OP_RETURN, script::Builder},
    script::PushBytesBuf,
};
use primitives::{BitcoinChain, SignerError};

use super::PlanOutput;

const MAX_OP_RETURN_BYTES: usize = 80;

pub(super) fn spend_outputs(request: &super::SpendRequest) -> Result<Vec<PlanOutput>, SignerError> {
    if request.payments.is_empty() || (request.is_max && request.payments.len() != 1) || request.payments.iter().try_fold(0u64, |sum, (_, v)| sum.checked_add(*v)) != Some(request.amount) {
        return SignerError::invalid_input_err("invalid transaction amount");
    }
    let mut outputs = Vec::new();
    for (address, amount) in &request.payments {
        let script = crate::signer::address::script_for_address(request.chain, address)?.script_pubkey;
        if !request.is_max && *amount < dust_threshold(request.chain, &script) {
            return Err(SignerError::DustThreshold);
        }
        outputs.push(PlanOutput::new(*amount, script));
    }
    if let Some(data) = &request.memo {
        outputs.push(op_return_output(data)?);
    }
    Ok(outputs)
}

pub(super) fn op_return_output(data: &[u8]) -> Result<PlanOutput, SignerError> {
    if data.len() > MAX_OP_RETURN_BYTES {
        return SignerError::invalid_input_err("Bitcoin memo is too large");
    }
    let push = PushBytesBuf::try_from(data.to_vec()).map_err(SignerError::from_display)?;
    Ok(PlanOutput::new(0, Builder::new().push_opcode(OP_RETURN).push_slice(push).into_script()))
}

pub(super) fn dust_threshold(chain: BitcoinChain, script_pubkey: &ScriptBuf) -> u64 {
    if script_pubkey.is_op_return() {
        return 0;
    }
    script_pubkey.minimal_non_dust().to_sat().saturating_mul(chain.dust_multiplier())
}
