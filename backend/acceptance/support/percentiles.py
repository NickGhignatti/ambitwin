import statistics

# below 100 samples the 99th percentile is just the maximum
MIN_SAMPLES_FOR_P99 = 100


def p99(samples: list[float]) -> float:
    if len(samples) < MIN_SAMPLES_FOR_P99:
        raise ValueError(
            f"p99 over {len(samples)} samples is just the max, not a "
            f"percentile — need at least {MIN_SAMPLES_FOR_P99}"
        )
    return statistics.quantiles(samples, n=100)[98]
