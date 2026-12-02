export const fishPetMoodList = [
  "idle",
  "thinking",
  "reading",
  "writing",
  "executing",
  "eating",
  "sleeping",
  "excited",
  "confused",
] as const;

export type FishPetMood = (typeof fishPetMoodList)[number];

export const fishPetActivityList = [
  "idle",
  "thinking",
  "reading",
  "writing",
  "executing",
  "surfingQq",
  "surfingBili",
] as const;

export type FishPetActivity = (typeof fishPetActivityList)[number];

export const fishPetInteractionList = [
  "pat",
  "poke",
  "bubble",
  "nap",
  "wake",
] as const;

export type FishPetInteraction = (typeof fishPetInteractionList)[number];

export const fishPetActionList = [
  "status",
  "feed",
  "setMood",
  "sayBubble",
  "interact",
  "activity",
  "openOverlay",
  "closeOverlay",
] as const;

export type FishPetAction = (typeof fishPetActionList)[number];

export interface FishPetLogEntry {
  timestamp: string;
  event: string;
  detail: string;
  mood: FishPetMood;
}

export interface FishPetState {
  petName: string;
  mood: FishPetMood;
  satiety: number;
  happiness: number;
  energy: number;
  tokensFed: number;
  level: number;
  xp: number;
  nextLevelXp: number;
  streakDays: number;
  lastFedAt: string;
  lastInteractAt: string;
  lastUpdatedAt: string;
  bubbleText: string;
  currentActivity: string;
  recentLogs: FishPetLogEntry[];
  overlayUrl?: string;
}

export interface FishPetConfig {
  petName: string;
  appetiteRate: number;
  autoOverlay: boolean;
  overlayPort: number;
}

export interface FishPetActionResult {
  action: FishPetAction;
  summary: string;
  state: FishPetState;
  leveledUp?: boolean;
  levelsGained?: number;
  overlayRunning?: boolean;
}
