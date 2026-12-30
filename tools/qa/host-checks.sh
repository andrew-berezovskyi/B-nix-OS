#!/usr/bin/env bash
# Run the locked host and portable target checks used by GitHub Actions.
set -euo pipefail
export PYTHONDONTWRITEBYTECODE=1

bash tools/qa/check-lock.sh

cargo fmt --all -- --check
rustfmt --edition 2024 --check userspace/elf-probe/main.rs
cargo clippy --locked -p bnix-memory -p bnix-elf -p bnix-initramfs -p bnix-render --all-targets -- -D warnings
cargo clippy --locked -p bnix-acpi -p bnix-fat32 -p bnix-gpt -p bnix-gui-protocol --all-targets -- -D warnings
cargo clippy --locked -p bnix-abi -p bnix-runtime --all-targets -- -D warnings
cargo clippy --locked -p bnix-calculator -p bnix-ui-focus -p bnix-ui-theme -p bnix-virtio-block --all-targets -- -D warnings
cargo clippy --locked -p bnix-task-monitor -p bnix-terminal-model -p bnix-virtio-pci --all-targets -- -D warnings
cargo clippy --locked -p bnix-vfs --features initramfs --all-targets -- -D warnings
cargo clippy --locked -p bnix-rootfs --no-default-features --all-targets -- -D warnings
cargo clippy --locked -p bnix-rootfs --no-default-features --features alloc --all-targets -- -D warnings
cargo clippy --locked -p bnix-files-path -p bnix-lifecycle -p bnix-preferences -p bnix-text-buffer --all-targets -- -D warnings
cargo clippy --locked -p bnix-text-layout -p bnix-package -p bnix-installer-model --all-targets -- -D warnings
cargo clippy --locked -p bnix-shell --lib -- -D warnings
cargo clippy --locked -p bnix-acpi -p bnix-fat32 -p bnix-render -p bnix-gpt -p bnix-gui-protocol --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-calculator -p bnix-ui-focus -p bnix-ui-theme -p bnix-virtio-block --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-task-monitor -p bnix-terminal-model -p bnix-virtio-pci --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-vfs --features initramfs --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-rootfs --no-default-features --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-rootfs --no-default-features --features alloc --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-files-path -p bnix-lifecycle -p bnix-preferences -p bnix-text-buffer --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-text-layout -p bnix-package -p bnix-installer-model --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p xtask --all-targets -- -D warnings
cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none --features vm-test -- -D warnings
cargo clippy --locked -p bnix-init -p bnix-shell --features bnix-init/supervisor --target x86_64-unknown-none -- -D warnings
BNIX_NATIVE_SLEEP_TRACE=1 cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-init -p bnix-shell --features bnix-init/sleep-probe,bnix-shell/sleep-probe --target x86_64-unknown-none -- -D warnings
BNIX_NATIVE_SLEEP_TRACE=1 BNIX_NATIVE_SLEEP_CANCEL_TRACE=1 cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-init -p bnix-shell --features bnix-init/sleep-cancel-probe,bnix-shell/sleep-probe --target x86_64-unknown-none -- -D warnings
BNIX_NATIVE_YIELD_TRACE=1 cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-init -p bnix-shell --features bnix-init/yield-probe,bnix-shell/yield-probe --target x86_64-unknown-none -- -D warnings
BNIX_NATIVE_IPC_WAKE_TRACE=1 cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-init -p bnix-shell --features bnix-init/ipc-wake-probe --target x86_64-unknown-none -- -D warnings
cargo test --locked -p bnix-acpi -p bnix-fat32 -p bnix-memory -p bnix-elf -p bnix-initramfs -p bnix-render -p bnix-gpt -p bnix-gui-protocol -p bnix-abi -p bnix-runtime -p bnix-shell -p xtask
cargo test --locked -p bnix-calculator -p bnix-ui-focus -p bnix-ui-theme -p bnix-virtio-block
cargo test --locked -p bnix-task-monitor -p bnix-terminal-model -p bnix-virtio-pci
cargo test --locked -p bnix-vfs --features initramfs
cargo test --locked -p bnix-rootfs --no-default-features
cargo test --locked -p bnix-rootfs --no-default-features --features alloc publication_guard
cargo test --locked -p bnix-files-path -p bnix-lifecycle -p bnix-preferences -p bnix-text-buffer
cargo test --locked -p bnix-text-layout -p bnix-package -p bnix-installer-model
python3 assets/fonts/verify.py
python3 assets/icons/fluent/verify.py
python3 crates/bnix-render/src/boot_contour/generate_leaf.py --check
rustc --edition 2024 --test -D warnings kernel/src/drivers/pci.rs -o target/pci-probe-host-tests
target/pci-probe-host-tests
cargo build --locked --lib -p bnix-gpt -p bnix-rootfs -p bnix-memory
inventory_shape=(
    --edition 2024 --test -D warnings kernel/src/drivers/pci_storage_native/shape.rs
    -L dependency=target/debug/deps
    --extern bnix_gpt=target/debug/libbnix_gpt.rlib
    --extern bnix_memory=target/debug/libbnix_memory.rlib
    --extern bnix_rootfs=target/debug/libbnix_rootfs.rlib
)
rustc "${inventory_shape[@]}" -o target/inventory-shape-host-tests
target/inventory-shape-host-tests
clippy-driver "${inventory_shape[@]}" -o target/inventory-shape-host-linted
# Keep the default inline guard above. Rebuild the same graph with owned
# guard maps, then exercise the driver with the writable feature selected.
cargo build --locked --lib -p bnix-gpt -p bnix-rootfs -p bnix-memory --features bnix-rootfs/alloc
heap_shape=("${inventory_shape[@]}" --cfg 'feature="storage-write-service"')
rustc "${heap_shape[@]}" -o target/inventory-shape-heap-tests
target/inventory-shape-heap-tests
clippy-driver "${heap_shape[@]}" -o target/inventory-shape-heap-linted
rustc --edition 2024 --test -D warnings kernel/src/boot/mp_topology.rs -o target/mp-topology-host-tests
target/mp-topology-host-tests
rustc --edition 2024 --test -D warnings kernel/src/boot/memory_map_policy.rs -o target/memory-map-policy-host-tests
target/memory-map-policy-host-tests
rustc --edition 2024 --test -D warnings kernel/src/arch/irq_lock.rs -o target/irq-lock-host-tests
target/irq-lock-host-tests
cargo build --locked -p bnix-memory
frame_dir=$(mktemp -d)
mkdir -p "$frame_dir/arch" "$frame_dir/memory/frame_access"
cp kernel/src/arch/irq_lock.rs "$frame_dir/arch/irq_lock.rs"
cp kernel/src/memory/frame_access.rs "$frame_dir/memory/frame_access.rs"
cp kernel/src/memory/frame_access/tests.rs "$frame_dir/memory/frame_access/tests.rs"
printf '%s\n' 'mod arch { pub(crate) mod irq_lock; }' 'mod memory { pub(crate) mod frame_access; }' > "$frame_dir/harness.rs"
rustc --edition 2024 --test -D warnings --extern bnix_memory=target/debug/libbnix_memory.rlib "$frame_dir/harness.rs" -o "$frame_dir/tests"
"$frame_dir/tests"
clippy-driver --edition 2024 --test -D warnings --extern bnix_memory=target/debug/libbnix_memory.rlib "$frame_dir/harness.rs" -o "$frame_dir/linted"
rustc --edition 2024 --test -D warnings kernel/src/memory/paging/space/activity.rs -o target/root-activity-host-tests
target/root-activity-host-tests
clippy-driver --edition 2024 --test -D warnings kernel/src/memory/paging/space/activity.rs -o target/root-activity-linted-tests
rustc --edition 2024 --test -D warnings kernel/src/memory/paging/space/identity.rs -o target/root-identity-host-tests
target/root-identity-host-tests
clippy-driver --edition 2024 --test -D warnings kernel/src/memory/paging/space/identity.rs -o target/root-identity-linted-tests
rustc --edition 2024 --test -D warnings kernel/src/arch/flush_clock/samples.rs -o target/flush-clock-samples-host-tests
target/flush-clock-samples-host-tests
clippy-driver --edition 2024 --test -D warnings kernel/src/arch/flush_clock/samples.rs -o target/flush-clock-samples-linted-tests
scheduler_dir=$(mktemp -d)
mkdir -p "$scheduler_dir/arch" "$scheduler_dir/process"
receipt=kernel/src/arch/local_apic_timer/receipt.rs
rustc --edition 2024 --test -D warnings "$receipt" -o "$scheduler_dir/timer-receipt-tests"
"$scheduler_dir/timer-receipt-tests"
clippy-driver --edition 2024 --test -D warnings "$receipt" -o "$scheduler_dir/timer-receipt-linted"
policy=kernel/src/arch/user/legacy_policy.rs
rustc --edition 2024 --test -D warnings "$policy" -o "$scheduler_dir/legacy-policy-tests"
"$scheduler_dir/legacy-policy-tests"
clippy-driver --edition 2024 --test -D warnings "$policy" -o "$scheduler_dir/legacy-policy-linted"
protection=kernel/src/arch/paging/user_policy.rs
rustc --edition 2024 --test -D warnings "$protection" -o "$scheduler_dir/protection-tests"
"$scheduler_dir/protection-tests"
clippy-driver --edition 2024 --test -D warnings "$protection" -o "$scheduler_dir/protection-linted"
cp kernel/src/arch/syscall_entry.rs "$scheduler_dir/syscall_entry.rs"
printf '%s\n' 'mod syscall_entry;' > "$scheduler_dir/entry_harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/entry_harness.rs" -o "$scheduler_dir/entry-tests"
"$scheduler_dir/entry-tests"
clippy-driver --edition 2024 --test -D warnings "$scheduler_dir/entry_harness.rs" -o "$scheduler_dir/entry-linted"
cp kernel/src/arch/irq_lock.rs "$scheduler_dir/arch/irq_lock.rs"
cp kernel/src/process/scheduler.rs "$scheduler_dir/process/scheduler.rs"
cp -R kernel/src/process/scheduler "$scheduler_dir/process/scheduler"
cp kernel/src/process/wait_queue.rs "$scheduler_dir/process/wait_queue.rs"
cp kernel/src/process/native_scheduler/processes/runnable_owner.rs "$scheduler_dir/runnable_owner.rs"
cp kernel/src/process/native_scheduler/processes/shutdown.rs "$scheduler_dir/shutdown.rs"
cp kernel/src/process/native_scheduler/processes/direct_map.rs "$scheduler_dir/direct_map.rs"
cp kernel/src/process/native_scheduler/processes/completion_inbox.rs "$scheduler_dir/completion_inbox.rs"
cp kernel/src/process/native_scheduler/processes/service_slots.rs "$scheduler_dir/service_slots.rs"
mkdir -p "$scheduler_dir/service_slots"
cp kernel/src/process/native_scheduler/processes/service_slots/tests.rs "$scheduler_dir/service_slots/tests.rs"
cp kernel/src/process/native_scheduler/processes/root_ledger.rs "$scheduler_dir/root_ledger.rs"
cp kernel/src/process/native_scheduler/processes/root_registry.rs "$scheduler_dir/root_registry.rs"
cp tools/qa/completion-roundtrip.rs "$scheduler_dir/completion_roundtrip.rs"
printf '%s\n' 'mod arch { pub(crate) mod irq_lock; }' 'mod process { pub(crate) mod scheduler; pub(crate) mod wait_queue; }' 'mod runnable_owner;' 'mod completion_inbox;' 'mod root_ledger;' 'mod root_registry;' 'mod completion_roundtrip;' > "$scheduler_dir/harness.rs"
printf '%s\n' 'mod service_slots;' 'mod direct_map;' 'mod shutdown;' >> "$scheduler_dir/harness.rs"
printf '#[path = "%s/kernel/src/memory/paging/space/activity.rs"] mod root_activity;\n' "$PWD" >> "$scheduler_dir/harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/harness.rs" -o "$scheduler_dir/tests"
"$scheduler_dir/tests"
clippy-driver --edition 2024 --test -D warnings "$scheduler_dir/harness.rs" -o "$scheduler_dir/linted-tests"
cp kernel/src/process/active_slots.rs "$scheduler_dir/active_slots.rs"
printf 'mod active_slots;\n' > "$scheduler_dir/active_slots_harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/active_slots_harness.rs" -o "$scheduler_dir/active-slots-tests"
"$scheduler_dir/active-slots-tests"
clippy-driver --edition 2024 --test -D warnings "$scheduler_dir/active_slots_harness.rs" -o "$scheduler_dir/active-slots-linted"
cp kernel/src/arch/tlb_shootdown/state.rs "$scheduler_dir/tlb_state.rs"
printf 'mod tlb_state;\n' > "$scheduler_dir/tlb_harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/tlb_harness.rs" -o "$scheduler_dir/tlb-tests"
"$scheduler_dir/tlb-tests"
cp kernel/src/arch/mp/registry.rs "$scheduler_dir/cpu_registry.rs"
cp kernel/src/arch/mp/entry_layout.rs "$scheduler_dir/entry_layout.rs"
printf 'mod cpu_registry;\nmod entry_layout;\n' > "$scheduler_dir/cpu_registry_harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/cpu_registry_harness.rs" -o "$scheduler_dir/cpu-registry-tests"
"$scheduler_dir/cpu-registry-tests"
cp kernel/src/arch/mp/control.rs "$scheduler_dir/ap_control.rs"
cp kernel/src/arch/mp/boot_tlb.rs "$scheduler_dir/boot_tlb.rs"
printf 'mod ap_control;\nuse ap_control as control;\nmod boot_tlb;\n' > "$scheduler_dir/ap_control_harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/ap_control_harness.rs" -o "$scheduler_dir/ap-control-tests"
"$scheduler_dir/ap-control-tests"
clippy-driver --edition 2024 --test -D warnings "$scheduler_dir/ap_control_harness.rs" -o "$scheduler_dir/ap-control-linted"
cp kernel/src/arch/local_apic/policy.rs "$scheduler_dir/apic_policy.rs"
printf 'mod apic_policy;\n' > "$scheduler_dir/apic_policy_harness.rs"
rustc --edition 2024 --test -D warnings "$scheduler_dir/apic_policy_harness.rs" -o "$scheduler_dir/apic-policy-tests"
"$scheduler_dir/apic-policy-tests"
clippy-driver --edition 2024 --test -D warnings "$scheduler_dir/apic_policy_harness.rs" -o "$scheduler_dir/apic-policy-linted"
bash tools/qa/compare-images.test.sh
bash tools/qa/portable-boundaries.sh . .
python3 -m unittest discover -s tools/qa -p test_boot_summary.py
python3 -m unittest discover -s tools/qa -p test_pci_hotplug.py
python3 -m unittest discover -s tools/qa -p test_durability_nbd.py
python3 -m unittest discover -s tools/qa -p test_native_precommit_failure.py
python3 -m unittest discover -s tools/qa -p test_native_checkpoint_reads.py
python3 -m unittest discover -s tools/qa -p test_stream_trace.py
python3 -m unittest discover -s tools/qa -p test_restart_clock.py
python3 -m unittest discover -s tools/qa -p test_virtio_file_crash.py
python3 -m unittest discover -s tools/qa -p test_replacement_cut_evidence.py
python3 -m unittest discover -s tools/qa -p test_combined_guard.py
python3 -m unittest discover -s tools/qa -p test_native_full_volume.py
