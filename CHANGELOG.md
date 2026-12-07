# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-08

### Added

- Design tokens (`tokens.css` dark and light themes), Tailwind CSS v4 theme mapping, self-hosted `Inter Variable` and `JetBrains Mono` fonts, and persistent theme toggle (`web/`).
- Accessible Radix UI primitives (`Button`, `Input`, `Dialog`, `Toast`, `Skeleton`, `EmptyState`, `Avatar`, `Badge`, `Tooltip`) with unit and `axe-core` tests.
- Clerk authentication integration (`@clerk/react`), protected routes, sign-in/sign-up pages, typed Zod-validated API client with fresh token injection, TanStack Query setup, and global error boundary.
- Centralized copy module (`lib/content/strings`), landing page, `/pricing` page reading `/api/v1/plans`, and `/privacy` page.
- Boards dashboard (`/boards`) with `All` / `Owned by me` / `Shared with me` tabs, create/rename/delete dialogs, undo delete toast, loading/empty/error states, and plan limit banner.
- Protected `/b/:id` board workspace placeholder route (UUID-validated), 404 page, dev/build Content-Security-Policy and security headers (`vite.config.ts` and `public/_headers`), and Playwright + `axe-core` accessibility smoke tests.
