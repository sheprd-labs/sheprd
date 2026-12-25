# Sheprd GUI Russian localization plan

## Goal
Add Russian (`ru`) locale to sheprd GUI, starting with Russian only.

## Phases
1. Fetch all English source files (en-US) — in progress (196/384).
2. Create `locales/ru/` skeleton copied from en-US — done (196 files currently).
3. Translate high-visibility UI strings:
   - app.ftl, about.ftl, settings, status, tabs, sidebar, onboarding.
4. Translate agent/chat/automations strings.
5. Translate browser/devtools strings.
6. Translate remaining files incrementally.
7. Verify build and locale loading (if toolchain available).

## Commit strategy
- One commit per phase with message like `feat(i18n): add Russian locale skeleton`.
- Keep changes small and reviewable.

## Notes
- Network is slow; fetch in batches of ~100 files.
- Missing files fall back to English.