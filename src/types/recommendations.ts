export type Capability =
  | "screen.capture"
  | "screen.record"
  | "image.ocr"
  | "image.resize"
  | "image.convert"
  | "video.compress"
  | "video.convert"
  | "pdf.merge"
  | "pdf.split"
  | "files.batch_rename"
  | "files.archive"
  | "system.info";

export type Platform = "macos" | "windows" | "linux" | "cross-platform";

export type ToolApplication = {
  id: string;
  name: string;
  executable?: string;
  free: boolean;
  installed: boolean;
  local: boolean;
  platform: Platform;
  requiresInternet: boolean;
  systemTool: boolean;
};

export type Recommendation = {
  application: ToolApplication;
  capability: Capability;
  explanation: string;
  id: string;
  instructionSteps: string[];
  score: number;
};
