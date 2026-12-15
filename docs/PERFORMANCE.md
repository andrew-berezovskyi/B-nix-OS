# Performance

The original M1 evidence recorded ten ordinary q35/TCG runs on WSL2 with 1024 MiB, five with one vCPU and five with two vCPUs. Measured process-to-exit time was 4.61–5.62 s, with a 4.78 s median and 5.62 s p95 by nearest rank. These values include OVMF and runner polling. The original per-case logs were written under `target/bnix/boot/`.

The kernel-entry-to-ready budget in the specification requires separate instrumentation. Throughput, idle CPU use, latency, and physical hardware performance remain unmeasured.
