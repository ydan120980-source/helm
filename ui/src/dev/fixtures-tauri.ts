import type { ComponentType } from "react";

// Production Tauri builds omit dev KitGallery & Probe fixtures to keep bundle parse/RAM lean.
export const islands: Record<string, ComponentType<any>> = {};
