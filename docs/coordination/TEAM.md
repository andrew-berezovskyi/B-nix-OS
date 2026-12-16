# B-nix OS team

The [original execution plan](EXECUTION_PLAN.md) and [six-role assignment](PARALLEL_PLAN.md) define responsibilities and scope. The original worker worktrees started at `0d2d8b7`; the applications and QA worktrees started at `a932d6e`. All five specialist worktrees are attached to the coordinator's chat. Agent IDs identify native workers for this session.

| Role | Agent | Work branch | Worktree on the development host |
| --- | --- | --- | --- |
| 01 Chief Architect and Team Lead | `/root` | `codex/team-lead` | `C:/Users/aa200/.codex/worktrees/84ae/OS` |
| 02 Kernel Engineer | `/root/kernel` | `codex/team-kernel` | `C:/Users/aa200/.codex/worktrees/team-kernel/OS` |
| 03 Graphics and Desktop Engineer | `/root/desktop` | `codex/team-desktop` | `C:/Users/aa200/.codex/worktrees/team-desktop/OS` |
| 04 Platform and Drivers Engineer | `/root/platform` | `codex/team-platform` | `C:/Users/aa200/.codex/worktrees/team-platform/OS` |
| 05 UI and Applications Engineer | `/root/apps` | `codex/team-apps` | `C:/Users/aa200/.codex/worktrees/team-apps/OS` |
| 06 QA, Security and Performance Engineer | `/root/qa` | `codex/team-qa` | `C:/Users/aa200/.codex/worktrees/team-qa/OS` |

The lead serializes shared ABI, workspace, boot entry, runner and CI changes and pushes verified work using the repository account. Workers write only assigned paths. Use per-worktree build outputs, VM firmware variables and logs. On resume, check which workers are live, inspect each branch and use [BOARD.md](BOARD.md) to avoid duplicating an assignment.

This client permits the lead and three running workers at once. Starting the fifth specialist while three were running returned the thread-limit error. The apps worker started when desktop finished its checkpoint. Rotate runnable slices at completion without replacing agents or reusing their worktrees.
