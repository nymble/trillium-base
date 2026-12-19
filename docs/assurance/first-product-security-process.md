<!--
Copyright (C) 2026 Paul Lambert
SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
-->
# Product security and secure build process

A repeatable process for handling vulnerabilities and building securely, written so it can
be shared across product repositories and co-owned with the IT Department. Product-specific
details stay in each repository; the process, the gate policy format and the reusable
workflow are common.

## Standards used

| Standard | Used for |
| --- | --- |
| FIRST PSIRT Services Framework, version 1.1 | Structure of the product security function: governance, intake, triage, remediation, disclosure, training |
| FIRST Guidelines and Practices for Multi-Party Vulnerability Coordination and Disclosure (MPCVD), version 1.1 | Coordinating issues that involve upstream projects or other vendors |
| FIRST CVSS v4.0 | Severity of a finding |
| FIRST EPSS | Probability that a vulnerability is exploited in the next 30 days |
| CISA Known Exploited Vulnerabilities (KEV) catalogue | Known exploitation |
| CERT/CC SSVC (with CISA coordinator decision points) | Decision-style triage: track, track*, attend, act. SSVC is not a FIRST standard |
| OpenVEX and OASIS CSAF 2.0 (VEX profile) | Machine-readable statements that a finding is not affected, fixed or affected. VEX is not a FIRST standard |

A permanently CVE-free build cannot be guaranteed: new kernel and package CVEs appear
continuously, and some firmware is not built from source. The goal is zero known,
unpatched, applicable vulnerabilities at release, with fast signed updates afterwards.

## Roles

Roles, not people:
- **Product security owner:** runs triage, keeps the VEX file and policy, decides releases.
- **Maintainer:** fixes findings in code, dependencies, kernel or image.
- **Reviewer:** reviews VEX statements and exceptions in pull requests.
- **Release owner:** signs and publishes releases, SBOMs and VEX.
- **IT Department:** co-owns shared baselines, the shared workflow and disclosure contacts.

## Process

1. **Prepare.** Publish a security contact and disclosure policy (`SECURITY.md`). Keep an SBOM for every release artifact. Pin build inputs and tools by commit or digest.
2. **Intake.** Findings arrive from scanners (the CI gate and its daily run), upstream advisories, the KEV catalogue, and reports to the security contact.
3. **Triage.** Record CVSS v4.0, EPSS and KEV status, then decide with SSVC-style outcomes:
   - **Act:** KEV, or high severity with high exploitation likelihood and exposure.
   - **Attend:** high severity without known exploitation.
   - **Track\*:** medium findings that need monitoring.
   - **Track:** low findings, or findings that do not apply.
4. **Applicability (VEX).** A finding that is associated but not relevant is recorded as a VEX statement, never dropped silently. A statement must give:
   - the vulnerability and the component with its version;
   - a status (`not_affected`, `affected`, `fixed`, `under_investigation`);
   - for `not_affected`, a justification (`component_not_present`, `vulnerable_code_not_present`, `vulnerable_code_not_in_execute_path`, `vulnerable_code_cannot_be_controlled_by_adversary`, `inline_mitigations_already_exist`);
   - `x_review.reviewer_role`, `x_review.evidence`, `x_review.reviewed_on` and `x_review.review_by`.

   Expired statements fail validation and must be re-reviewed. The review window is at most 180 days.
5. **Remediate.** Update, backport, mitigate or remove the component. Deliver through the signed update channel. Security updates on units are shown for manual approval.
6. **Coordinate and disclose.** Follow MPCVD v1.1 when upstream projects or other vendors are involved: shared timelines, embargo handling and credit. Publish advisories in CSAF 2.0 with VEX.
7. **Review.** Track time to triage and remediation, open findings by tier, and upcoming VEX expiries.

## Secure build and CVE gate

- Locked dependencies (`--locked`), pinned tool and action commits, read-only workflow permissions.
- SBOM per artifact (CycloneDX for Rust and Debian packages, SPDX for the image).
- The gate runs cargo-deny, builds a CycloneDX SBOM, scans with grype, and validates the policy, VEX file and cargo-deny review dates.
- Policy: [`security/cve-gate.toml`](../../security/cve-gate.toml). Fail conditions: KEV not fixed or covered by VEX; Critical or High with a fix available; Rust advisory without a dated exception; expired or invalid VEX.
- Phase 1 is report-only. Enforcement follows once existing findings are triaged into fixes or VEX statements.
- Required checks on the main branch stay in place; the gate becomes a required check when it moves to enforce mode.

Files:
- Reusable workflow: [`.github/workflows/cve-gate-reusable.yml`](../../.github/workflows/cve-gate-reusable.yml) (`workflow_call`).
- Caller: [`.github/workflows/cve-gate.yml`](../../.github/workflows/cve-gate.yml).
- VEX: [`security/vex.openvex.json`](../../security/vex.openvex.json).
- Validator: `tbase_core::cve_gate`, run as `trillium-base security gate`.

## Shared and per-repository parts

| Shared (template repository, potentially co-owned with the IT Department) | Each product repository |
| --- | --- |
| This process, disclosure policy template, default gate policy, VEX validation rules, reusable workflow, scanner pins, hardening baseline definitions | Caller workflow, `security/cve-gate.toml` overrides, `security/vex.openvex.json`, SBOMs, threat model, kernel fragment, pod manifests and trust tiers |

Until a shared repository exists, other repositories can copy `security/` and call the
reusable workflow from this repository pinned to a commit.
