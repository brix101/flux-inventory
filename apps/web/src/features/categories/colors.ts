type ColorOption = {
  value: string;
  label: string;
};

type ColorGroup = {
  name: string;
  colors: readonly ColorOption[];
};

export const COLOR_GROUPS: readonly ColorGroup[] = [
  {
    name: "Neutral",
    colors: [
      { value: "#6B7280", label: "Gray" },
      { value: "#111827", label: "Gray 900" },
      { value: "#374151", label: "Gray 700" },
      { value: "#9CA3AF", label: "Gray 400" },
    ],
  },
  {
    name: "Warm",
    colors: [
      { value: "#DC2626", label: "Red 600" },
      { value: "#EF4444", label: "Red" },
      { value: "#FB7185", label: "Rose 400" },
      { value: "#EA580C", label: "Orange 600" },
      { value: "#F97316", label: "Orange" },
      { value: "#F59E0B", label: "Amber" },
      { value: "#EAB308", label: "Yellow" },
    ],
  },
  {
    name: "Cool",
    colors: [
      { value: "#84CC16", label: "Lime" },
      { value: "#16A34A", label: "Green 600" },
      { value: "#22C55E", label: "Green" },
      { value: "#10B981", label: "Emerald" },
      { value: "#14B8A6", label: "Teal" },
      { value: "#06B6D4", label: "Cyan" },
      { value: "#0EA5E9", label: "Sky" },
      { value: "#3B82F6", label: "Blue" },
      { value: "#4F46E5", label: "Indigo" },
    ],
  },
  {
    name: "Accent",
    colors: [
      { value: "#8B5CF6", label: "Purple" },
      { value: "#A855F7", label: "Violet" },
      { value: "#D946EF", label: "Fuchsia" },
      { value: "#EC4899", label: "Pink" },
      { value: "#F43F5E", label: "Rose" },
    ],
  },
] as const;

export const PRESET_COLORS: readonly ColorOption[] = COLOR_GROUPS.flatMap((group) => group.colors);
