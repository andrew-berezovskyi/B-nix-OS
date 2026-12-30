# Local root withdrawal and the remote barrier

The ordinary BSP runs one slice under an exclusive process root. The local
CR3 switch and restore rely on CR4.PGE and CR4.PCIDE staying clear. Check
both before admission and again after return, alongside the exact CPU,
masked interrupts and inactive root checks. Failed return validation must
retain the pin and direct-map charge. The IRQ leaf in `371d671` serializes
root bookkeeping. It cannot invalidate translations on a different CPU.

## Before enabling peers

The upper page-table branches are shared. A BSP editor removes a writable
direct alias before publishing a user leaf and restores it before frame
reuse. Closing direct-map admission and draining physical charges excludes
running slices but does not evict a parked CPU's cached translations.

Remote implementation must establish these ordered barriers:

1. Close admission and drain existing readers through verified local root
   restoration. Identify every CPU that could retain the changed mappings.
2. Publish the page-table edits and invalidate affected local translations.
   Require each target to acknowledge invalidation of that exact edit before
   dependent publication or frame reuse. Deferral for a parked peer requires
   enforced exclusion from stale aliases, including interrupt paths, until it
   catches up before its first access.
3. Retain affected resources on missing or stale acknowledgments. Reopen only
   after all required evidence is complete. The VM range probe alone supplies
   no ordinary target set, runtime interrupt service or reclamation authority.
