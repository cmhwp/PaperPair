import type { ReactNode } from "react";
import { Dialog as Sheet } from "@base-ui/react/dialog";
import { Menu } from "@base-ui/react/menu";
import {
	BookOpen,
	Files,
	History,
	FileText,
	Bot,
	FolderOpen,
	Languages,
	Play,
	Sparkles,
	PanelRight,
	X,
	ScanText,
	ArrowUp,
	ListTree,
	Check,
	MousePointer2,
	ArrowRight,
	FileCode2,
	Globe,
	ChevronDown,
	Search,
	SlidersHorizontal,
	FileStack,
	LoaderCircle,
	ChevronRight,
	MessageSquareText,
	Feather,
	Scissors,
	ChartNoAxesCombined,
	Braces,
	NotebookPen,
	ChevronLeft,
	ChevronsLeftRight,
	CornerDownLeft,
	Rows3,
	Settings2,
	Plus,
	Minus,
	TextCursorInput,
	CircleCheck,
	PenLine,
	ListFilter,
	WandSparkles,
} from "lucide-react";

const icons = {
	book: BookOpen,
	sheets: Files,
	history: History,
	pdf: FileText,
	agents: Bot,
	folder: FolderOpen,
	translate: Languages,
	play: Play,
	spark: Sparkles,
	panel: PanelRight,
	close: X,
	range: ScanText,
	send: ArrowUp,
	list: ListTree,
	check: Check,
	pointer: MousePointer2,
	arrow: ArrowRight,
	file: FileCode2,
	globe: Globe,
	down: ChevronDown,
	search: Search,
	settings: SlidersHorizontal,
	files: FileStack,
	loading: LoaderCircle,
	next: ChevronRight,
	explain: MessageSquareText,
	polish: Feather,
	short: Scissors,
	data: ChartNoAxesCombined,
	source: Braces,
	note: NotebookPen,
	previous: ChevronLeft,
	adjust: ChevronsLeftRight,
	enter: CornerDownLeft,
	rows: Rows3,
	preferences: Settings2,
	plus: Plus,
	minus: Minus,
	text: TextCursorInput,
	verified: CircleCheck,
	edit: PenLine,
	filter: ListFilter,
	wand: WandSparkles,
};
export type IconName = keyof typeof icons;
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
	const Glyph = icons[name];
	return (
		<Glyph
			size={size}
			strokeWidth={1.75}
			aria-hidden="true"
			className={name === "loading" ? "rotate" : undefined}
		/>
	);
}

export function Dialog({
	title,
	close,
	children,
}: {
	title: string;
	close: () => void;
	children: ReactNode;
}) {
	return (
		<Sheet.Root
			defaultOpen
			onOpenChange={(open) => {
				if (!open) close();
			}}
		>
			<Sheet.Portal>
				<Sheet.Backdrop className="sheet-backdrop" />
				<Sheet.Popup className="drawer">
					<div className="drawerhead">
						<Sheet.Title>{title}</Sheet.Title>
						<Sheet.Close aria-label="关闭面板">
							<Icon name="close" size={18} />
						</Sheet.Close>
					</div>
					{children}
				</Sheet.Popup>
			</Sheet.Portal>
		</Sheet.Root>
	);
}

export function ChoiceMenu({
	label,
	icon,
	caption,
	items,
	value,
	change,
}: {
	label: string;
	icon: IconName;
	caption: string;
	items: { label: string; id: string }[];
	value?: string;
	change: (v: string) => void;
}) {
	return (
		<Menu.Root>
			<Menu.Trigger
				className="tool-trigger"
				aria-label={label}
				title={caption}
				disabled={!items.length}
			>
				<Icon name={icon} />
				<span>{caption}</span>
				<Icon name="down" size={13} />
			</Menu.Trigger>
			<Menu.Portal>
				<Menu.Positioner className="float-layer" sideOffset={6} align="start">
					<Menu.Popup className="tool-menu" aria-label={label}>
						{items.map((item) => (
							<Menu.Item
								key={item.id}
								onClick={() => change(item.id)}
								className="tool-item"
							>
								<span>{item.label}</span>
								{item.id === value && <Icon name="check" size={15} />}
							</Menu.Item>
						))}
					</Menu.Popup>
				</Menu.Positioner>
			</Menu.Portal>
		</Menu.Root>
	);
}
