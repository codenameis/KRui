# KRui용 Rust STE Antigravity 패치 팩 (v2)

## 변경 요약
1. **`AGENTS.md` (KRui 실제 문서 기준 수정)**
   - 기존 KRui 목표·절대 규칙(ADR-0002)·클린 코드 가드레일·DSL 요약·11개 규칙 강제 매트릭스 **100% 보존**
   - §6에서 사용하지 않는 `.agents/skills/rust-ufe` 제거
   - §6 `.agents/agents/rust-ste-reviewer/agent.md`에 **Cold Source-Only** 원칙 명시 (`archgate`/`clippy`/`test` 실행 및 하네스 아티팩트 조회 금지, 빌더/Probe 루프와 역할 분리)
   - §4 작업 루프 요약 및 §5 규칙 강제 매트릭스에 **선택적 정형 검증(`just kani` / `just kani-harness <name>`)** 추가
2. **하네스 ↔ 리뷰어 충돌 해소 및 `just kani` 반영 (`.agents/` 스킬·서브에이전트)**
   - `.agents/skills/rust-ste-harness/SKILL.md`
   - `.agents/skills/rust-ste-harness/references/antigravity-runtime.md` (§4 Cold Source-Only 통일)
   - `.agents/skills/rust-ste-harness/references/harness-templates.md` (`just kani` + `cfg(kani)` 반영)
   - `.agents/agents/rust-ste-reviewer/agent.md` (Cold Source-Only 통일)
3. **KRui 무설치형(Standalone Zero-Footprint) 보호**
   - KRui `AGENTS.md` §4의 `저장소 내 설정/캐시 파일 생성 금지` 원칙을 지키기 위해 `.agents/hooks.json`은 제외했습니다.
   - 기존 KRui `justfile`(`just targets` 등)을 덮어쓰지 않도록 `justfile.kani.snippet`으로 분리했습니다.

## 적용 방법
1. 압축 해제 후 `AGENTS.md`와 `.agents/` 폴더를 KRui 프로젝트 루트에 덮어씁니다.
   - 기존 `.agents/skills/rust-ufe` 폴더가 남아 있다면 수동 삭제하세요.
2. `justfile.kani.snippet`의 `kani`, `kani-harness` 레시피를 기존 KRui `justfile` 끝에 추가합니다.
3. 실제 `#[cfg(kani)]` 프루프 하네스를 처음 추가할 때 루트 `Cargo.toml`의 `[workspace.lints.rust]`에 아래 1줄을 추가합니다:
   ```toml
   unexpected_cfgs = { level = "warn", check-cfg = ['cfg(kani)'] }
   ```
