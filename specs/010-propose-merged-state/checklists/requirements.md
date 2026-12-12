# Specification Quality Checklist: Merged-upstream detection in `move --propose` without `--fetch`

**Purpose**: Validate specification completeness and quality before proceeding to planning
**Created**: 2026-12-12
**Feature**: [spec.md](../spec.md)

## Content Quality

- [x] No implementation details (languages, frameworks, APIs)
- [x] Focused on user value and business needs
- [x] Written for non-technical stakeholders
- [x] All mandatory sections completed

## Requirement Completeness

- [x] No [NEEDS CLARIFICATION] markers remain
- [x] Requirements are testable and unambiguous
- [x] Success criteria are measurable
- [x] Success criteria are technology-agnostic (no implementation details)
- [x] All acceptance scenarios are defined
- [x] Edge cases are identified
- [x] Scope is clearly bounded
- [x] Dependencies and assumptions identified

## Feature Readiness

- [x] All functional requirements have clear acceptance criteria
- [x] User scenarios cover primary flows
- [x] Feature meets measurable outcomes defined in Success Criteria
- [x] No implementation details leak into specification

## Notes

- debaser is a CLI, so its commands, options, output lines and the `gh` tool it calls are user-visible behavior, not implementation details. The spec names no Rust module, function or crate.
- This spec redoes spec 004 (pre-Rust-port) from the same brainstorm. The substance is carried over verbatim because it already survived clarify, code review and deep review there.
- The brainstorm's three open questions resolve as the 004 clarify session decided them (2026-11-26, user answers): lookup failures are classified (FR-007: PR-naming failures are single-PR, everything else marks gh unavailable for the run; 15 s per lookup), no batched query (FR-001: one lookup per PR, within SC-004's budget), and no `--fetch` hint, but the same progress note `--fetch` prints when a merged PR's merge commit is not in the last fetch (Edge Cases).
- Scope is bounded by FR-008 and SC-004: no new option, setting, file or persistent state; only `move --propose` without `--fetch` changes.
- Validation passed on the first iteration.
