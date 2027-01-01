use std::sync::Arc;

use super::{CalendarProvider, Everything, Located, SaveRequest, WriteContext, stored};
use crate::error::Result;
use crate::model::{Calendar, Changes, EventId, SourceKind};
use crate::moving::Arrival;
use crate::recur::EditScope;
use crate::store::{Batch, EventMove, Store, WholeEvent};

/// Calendars that exist only in the device database.
pub struct LocalProvider {
    store: Arc<Store>,
}

impl LocalProvider {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

impl CalendarProvider for LocalProvider {
    fn source(&self) -> SourceKind {
        SourceKind::Local
    }

    fn save(&self, request: &SaveRequest<'_>) -> Result<EventId> {
        let plan = stored::plan_save(request)?;
        let calendar_id = &request.calendar.id;
        match request.move_to {
            Some(to) => {
                self.store
                    .apply_changes_and_move(&plan.changes, calendar_id, &plan.saved, to)?
            }
            None => self.store.apply_changes(&plan.changes, calendar_id)?,
        }
        Ok(plan.saved)
    }

    fn delete(
        &self,
        calendar: &Calendar,
        target: &Located,
        scope: EditScope,
        context: &WriteContext<'_>,
    ) -> Result<()> {
        let changes = stored::plan_delete(target, scope, context)?;
        self.store.apply_changes(&changes, &calendar.id)
    }

    fn everything(
        &self,
        calendar: &Calendar,
        _fully: bool,
        context: &WriteContext<'_>,
    ) -> Result<Everything> {
        stored::everything(&self.store, &calendar.id, context.device_zone)
    }

    fn adopt(
        &self,
        calendar: &Calendar,
        arrival: &Arrival,
        _context: &WriteContext<'_>,
    ) -> Result<EventId> {
        let WholeEvent { event, overrides } = &arrival.whole;
        let rows = std::iter::once(event).chain(overrides).cloned();
        let changes = Changes {
            upsert: rows.collect(),
            delete: Vec::new(),
        };
        self.store.commit(&Batch {
            changes: vec![(calendar.id.clone(), changes)],
            renamed: arrival.renamed.clone(),
            moves: (arrival.from.iter().cloned())
                .map(|from| EventMove {
                    from,
                    calendar: calendar.id.clone(),
                    uid: event.uid.clone(),
                })
                .collect(),
            ..Batch::default()
        })?;
        Ok(event.id.clone())
    }

    fn remove_calendar(&self, calendar: &Calendar) -> Result<()> {
        self.store.delete_calendar(&calendar.id)?;
        Ok(())
    }
}
