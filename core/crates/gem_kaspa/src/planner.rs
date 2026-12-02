use std::cmp::Reverse;
use std::error::Error;

use primitives::UTXO;

const KIP9_STORAGE_MASS_CONSTANT: u128 = 1_000_000_000_000;
const DUST_CHANGE_THRESHOLD_SOMPI: u64 = 100_000; // 0.001 KAS
const MIN_RELAY_FEE_SOMPI: u64 = 1_000;

#[derive(Debug, Clone)]
pub struct KaspaTransferPlan {
    pub inputs: Vec<UTXO>,
    pub send_amount: u64,
    pub change_amount: u64,
    pub fee: u64,
}

pub fn estimate_kaspa_mass(inputs: &[u64], outputs: &[u64]) -> u64 {
    let input_count = inputs.len() as u64;
    let output_count = outputs.len() as u64;
    // Standard serialized size + 1000 sigop mass per P2PK input
    let compute_mass = 240 + input_count * 1_180 + output_count * 54;

    let input_sum: u128 = inputs.iter().map(|&v| u128::from(v)).sum();
    let storage_mass = if input_sum == 0 || outputs.contains(&0) {
        0
    } else {
        let out_harmonic_sum: u128 = outputs.iter().map(|&v| KIP9_STORAGE_MASS_CONSTANT / u128::from(v)).sum();
        let in_term = (KIP9_STORAGE_MASS_CONSTANT * u128::from(input_count) * u128::from(input_count)) / input_sum;
        out_harmonic_sum.saturating_sub(in_term) as u64
    };

    compute_mass.max(storage_mass)
}

pub fn plan_kaspa_transfer(utxos: &[UTXO], amount: u64, feerate_sompi_per_gram: u64, is_max_value: bool) -> Result<KaspaTransferPlan, Box<dyn Error + Send + Sync>> {
    if utxos.is_empty() {
        return Err("No Kaspa UTXOs available to spend".into());
    }

    let rate = feerate_sompi_per_gram.max(1);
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
        let mass = estimate_kaspa_mass(&input_values, &[provisional_send]);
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
        let mass = estimate_kaspa_mass(&input_values, &outputs);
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
            let exact_mass = estimate_kaspa_mass(&input_values, &[amount, rem]);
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
