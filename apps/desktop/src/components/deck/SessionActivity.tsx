import { ListChecks } from 'lucide-react';
import type { TaskSummary, TranslateFn } from '../../lib/types';

export function SessionActivity({ tasks, output, t }: { tasks: TaskSummary[]; output: string; t: TranslateFn }) {
  return (
    <section className="deck-card session-activity">
      <div className="deck-section-heading"><h2>{t('hud.tasksTitle')}</h2><span>{tasks.length}</span></div>
      {tasks.length === 0 ? (
        <div className="deck-empty"><ListChecks aria-hidden="true" size={26} /><p>{t('hud.tasksEmpty')}</p></div>
      ) : (
        <ol className="task-timeline">
          {tasks.slice(0, 12).map((task) => (
            <li key={task.id}><span className="task-timeline-dot" aria-hidden="true" /><span>{task.summary}</span><span className="task-state">{task.status}</span></li>
          ))}
        </ol>
      )}
      {output && <p className="deck-output whitespace-pre-wrap break-words">{output}</p>}
    </section>
  );
}
