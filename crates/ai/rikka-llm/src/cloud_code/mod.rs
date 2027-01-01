mod decode;
mod encode;
mod legs;
mod part;
mod schema;
mod signature;
mod stream;

use std::sync::Arc;

use rikka_net::HeaderMap;

use crate::assembler;
use crate::error::Result;
use crate::model::Model;
use crate::model_info::ModelInfo;
use crate::provider::{Call, Provider};
use crate::random;
use crate::request::Request;
use crate::response::Response;
use crate::stream::Stream;
use crate::transport::{Events, Transport};
use crate::vendor::Vendor;

/// Gemini's protocol inside the envelope of Google's Cloud Code. Every answer streams.
#[must_use]
#[derive(Debug, Clone)]
pub struct CloudCode {
    transport: Transport,
    model: ModelInfo,
    project: String,
    session: String,
}

impl CloudCode {
    pub fn new(transport: Transport, model: ModelInfo, project: impl Into<String>) -> CloudCode {
        CloudCode {
            transport,
            model,
            project: project.into(),
            session: random::uuid(),
        }
    }

    pub fn build(self) -> Model {
        Model::new(Arc::new(self))
    }

    async fn leg(&self, request: &Request, continuation: Option<&str>) -> Result<Events> {
        let body = encode::body(request, self, continuation);
        self.transport
            .events(body, request, &HeaderMap::new())
            .await
    }
}

impl Provider for CloudCode {
    fn vendor(&self) -> Vendor {
        Vendor::Antigravity
    }

    fn model(&self) -> &str {
        self.model.id()
    }

    fn send<'a>(&'a self, request: &'a Request) -> Call<'a, Response> {
        Box::pin(async move { self.stream(request).await?.response().await })
    }

    fn stream<'a>(&'a self, request: &'a Request) -> Call<'a, Stream> {
        Box::pin(async move {
            let first = self.leg(request, None).await?;
            let frames = legs::followed(self.clone(), request.clone(), first);
            Ok(assembler::assemble(frames, stream::Assembler::default()))
        })
    }
}
