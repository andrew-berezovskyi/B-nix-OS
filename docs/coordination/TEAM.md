# B-nix OS team

The [owner's execution plan](EXECUTION_PLAN.md) defines responsibilities and scope. The worktrees below were created on the same Git repository from `0d2d8b7`. They were attached to the coordinator's chat. Agent IDs identify native workers for this session.

| Role | Agent | Work branch | Worktree on the development host |
| --- | --- | --- | --- |
| 01 Chief Architect and Team Lead | `/root` | `codex/team-lead` | `C:/Users/aa200/.codex/worktrees/84ae/OS` |
| 02 Kernel Engineer | `/root/kernel` | `codex/team-kernel` | `C:/Users/aa200/.codex/worktrees/team-kernel/OS` |
| 03 Desktop and UI Engineer | `/root/desktop` | `codex/team-desktop` | `C:/Users/aa200/.codex/worktrees/team-desktop/OS` |
| 04 Platform and Drivers Engineer | `/root/platform` | `codex/team-platform` | `C:/Users/aa200/.codex/worktrees/team-platform/OS` |

The lead serializes shared ABI, workspace, boot entry, runner and CI changes and pushes verified work using the repository account. Workers write only assigned paths. Use per-worktree build outputs, VM firmware variables and logs. On resume, check which workers are live, inspect each branch and use [BOARD.md](BOARD.md) to avoid duplicating an assignment.
