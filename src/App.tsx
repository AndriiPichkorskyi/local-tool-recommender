import "./App.css";
import CommandPalette from "./features/command-palette/CommandPalette";

/**
 * Root application shell for the compact Local Tool Recommender palette.
 */
function App() {
  return (
    <main className="app-shell">
      <CommandPalette />
    </main>
  );
}

export default App;
