use std::cmp::Reverse;
use std::error::Error;

use primitives::UTXO;

const KIP9_STORAGE_MASS_CONSTANT: u128 = 1_000_000_000_000;
const DUST_CHANGE_THRESHOLD_SOMPI: u64 = 100_000; // 0.001 KAS
const MIN_RELAY_FEE_SOMPI: u64 = 1_000;
const MIN_RELAY_FEE_RATE: u64 = 100;
const V0_TRANSACTION_OVERHEAD: u64 = 94;
const SCHNORR_INPUT_SIZE: u64 = 118;
const SCHNORR_CHANGE_SCRIPT_SIZE: u64 = 34;
const OUTPUT_OVERHEAD: u64 = 18;
const SCRIPT_VERSION_SIZE: u64 = 2;
const MASS_PER_SCRIPT_PUBLIC_KEY_BYTE: u64 = 10;
const MASS_PER_SIGOP: u64 = 1_000;
const TRANSIENT_MASS_PER_BYTE: u64 = 2;

#[derive(Debug, Clone)]
pub struct KaspaTransferPlan {
    pub inputs: Vec<UTXO>,
    pub send_amount: u64,
    pub change_amount: u64,
    pub fee: u64,
}

fn estimate_kaspa_mass(inputs: &[u64], outputs: &[u64], recipient_script_size: usize) -> u64 {
    let input_count = inputs.len() as u64;
    let output_count = outputs.len() as u64;
    let script_size = recipient_script_size as u64 + (output_count - 1) * SCHNORR_CHANGE_SCRIPT_SIZE;
    let serialized_size = V0_TRANSACTION_OVERHEAD + input_count * SCHNORR_INPUT_SIZE + output_count * OUTPUT_OVERHEAD + script_size;
    let script_mass = (script_size + output_count * SCRIPT_VERSION_SIZE) * MASS_PER_SCRIPT_PUBLIC_KEY_BYTE;
    let compute_mass = serialized_size + script_mass + input_count * MASS_PER_SIGOP;
    let normalized_transient_mass = serialized_size * TRANSIENT_MASS_PER_BYTE;

    let input_sum: u128 = inputs.iter().map(|&v| u128::from(v)).sum();
    let storage_mass = if input_sum == 0 || outputs.contains(&0) {
        0
    } else {
        let out_harmonic_sum: u128 = outputs.iter().map(|&v| KIP9_STORAGE_MASS_CONSTANT / u128::from(v)).sum();
        let in_term = (KIP9_STORAGE_MASS_CONSTANT * u128::from(input_count) * u128::from(input_count)) / input_sum;
        out_harmonic_sum.saturating_sub(in_term) as u64
    };

    compute_mass.max(normalized_transient_mass).max(storage_mass)
}

pub fn plan_kaspa_transfer(utxos: &[UTXO], amount: u64, feerate_sompi_per_gram: u64, is_max_value: bool, recipient_script_size: usize) -> Result<KaspaTransferPlan, Box<dyn Error + Send + Sync>> {
    if utxos.is_empty() {
        return Err("No Kaspa UTXOs available to spend".into());
    }

    let rate = feerate_sompi_per_gram.max(MIN_RELAY_FEE_RATE);
    let mut sorted = utxos.to_vec();
    sorted.sort_by_key(|u| Reverse(u.value_u64().unwrap_or(0)));

    if is_max_value {
        let mut inputs = Vec::new();
        let mut input_values = Vec::new();
        let mut total_in = 0u64;
        for utxo in sorted {
            let val = utxo.value_u64()?;
            total_in = total_in.checked_add(val).ok_or("Kaspa input sum overflow")?;
            input_values.push(val);
            inputs.push(utxo);
        }
        if total_in == 0 {
            return Err("Insufficient Kaspa balance".into());
        }
        let provisional_send = total_in.saturating_sub(MIN_RELAY_FEE_SOMPI).max(1);
        let mass = estimate_kaspa_mass(&input_values, &[provisional_send], recipient_script_size);
        let fee = mass.saturating_mul(rate).max(MIN_RELAY_FEE_SOMPI);
        if total_in <= fee {
            return Err("Insufficient Kaspa balance to cover network fee".into());
        }
        return Ok(KaspaTransferPlan {
            inputs,
            send_amount: total_in - fee,
            change_amount: 0,
            fee,
        });
    }

    if amount == 0 {
        return Err("Kaspa transfer amount must be greater than zero".into());
    }

    let mut inputs = Vec::new();
    let mut input_values = Vec::new();
    let mut total_in = 0u64;
    for utxo in sorted {
        let val = utxo.value_u64()?;
        total_in = total_in.checked_add(val).ok_or("Kaspa input sum overflow")?;
        input_values.push(val);
        inputs.push(utxo);

        let initial_change = total_in.saturating_sub(amount);
        let outputs = if initial_change > DUST_CHANGE_THRESHOLD_SOMPI { vec![amount, initial_change] } else { vec![amount] };
        let mass = estimate_kaspa_mass(&input_values, &outputs, recipient_script_size);
        let fee = mass.saturating_mul(rate).max(MIN_RELAY_FEE_SOMPI);
        if let Some(rem) = total_in.checked_sub(amount.saturating_add(fee)) {
            if rem <= DUST_CHANGE_THRESHOLD_SOMPI {
                return Ok(KaspaTransferPlan {
                    inputs,
                    send_amount: amount,
                    change_amount: 0,
                    fee: total_in - amount,
                });
            }
            // Recompute fee accurately now that exact change amount is known
            let exact_mass = estimate_kaspa_mass(&input_values, &[amount, rem], recipient_script_size);
            let exact_fee = exact_mass.saturating_mul(rate).max(MIN_RELAY_FEE_SOMPI);
            if let Some(exact_change) = total_in.checked_sub(amount.saturating_add(exact_fee)) {
                if exact_change <= DUST_CHANGE_THRESHOLD_SOMPI {
                    return Ok(KaspaTransferPlan {
                        inputs,
                        send_amount: amount,
                        change_amount: 0,
                        fee: total_in - amount,
                    });
                }
                return Ok(KaspaTransferPlan {
                    inputs,
                    send_amount: amount,
                    change_amount: exact_change,
                    fee: exact_fee,
                });
            }
        }
    }

    Err("Insufficient Kaspa UTXO balance for amount and fee".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plan_kaspa_transfer_covers_mainnet_relay_fee() {
        let utxos = [UTXO {
            transaction_id: "00".repeat(32),
            vout: 0,
            value: 50_000_000_000u64.into(),
            address: String::new(),
        }];
        let plan = plan_kaspa_transfer(&utxos, 20_000_000_000, 100, false, 34).unwrap();
        assert_eq!(plan.fee, 203_600);
        assert_eq!(plan.change_amount, 29_999_796_400);
        assert_eq!(plan_kaspa_transfer(&utxos, 20_000_000_000, 1, false, 35).unwrap().fee, 204_700);
        let max = plan_kaspa_transfer(&utxos, 0, 100, true, 34).unwrap();
        assert_eq!((max.send_amount, max.change_amount, max.fee), (49_999_837_600, 0, 162_400));
    }
}
