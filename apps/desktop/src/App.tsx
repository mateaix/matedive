import { FloatingAssistant } from './components/FloatingAssistant';
import { OverlayStage } from './components/OverlayStage';

export function App() {
  const params = new URLSearchParams(window.location.search);
  const view = params.get('view');
  if (view === 'overlay') {
    return <OverlayStage />;
  }
  return <FloatingAssistant />;
}
