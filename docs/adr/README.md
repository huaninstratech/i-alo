# Architecture Decision Records

One file per decision: `NNNN-<kebab-name>.md`, numbered from `0001`, never renumbered.

## Template

```markdown
# ADR-0001: <Decision title>

- **Status:** proposed | accepted | superseded by ADR-NNNN | deprecated
- **Date:** YYYY-MM-DD
- **Deciders:** <names/roles>

## Context

Forces at play, constraints, evidence (capture note, upstream behaviour).

## Decision

What we will do, in one paragraph, present tense.

## Consequences

- Positive:
- Negative:
- Follow-ups:

## Alternatives Considered

| Option | Why rejected |
| :--- | :--- |
```

## Index

| ADR | Title | Status |
| :--- | :--- | :--- |
| [0004](0004-gateway-remote-mode.md) | Chế độ máy đại diện (gateway) cho nhiều thiết bị | Proposed |
| [0005](0005-own-release-feed.md) | Nhận cập nhật từ repo `huaninstratech/i-alo` thay vì repo gốc | Proposed |
| [0006](0006-os-credential-storage.md) | Lưu khoá bí mật trong kho khoá của hệ điều hành | Proposed |
| [0007](0007-ai-tasks-from-conversations.md) | AI tách công việc từ hội thoại | Proposed |
| [0008](0008-idrive-e2-media-and-backup.md) | Chép media và sao lưu mã hoá lên IDrive e2 | Proposed |

Related domain language lives in [`/GLOSSARY.md`](../../GLOSSARY.md).
